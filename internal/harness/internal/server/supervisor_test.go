package server

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/stepclock"
)

type stubLife struct {
	ctx context.Context
	wg  *sync.WaitGroup
}

func (l stubLife) Context() context.Context { return l.ctx }
func (l stubLife) Go(_ string, fn func()) bool {
	if l.wg != nil {
		l.wg.Add(1)
		go func() {
			defer l.wg.Done()
			fn()
		}()
		return true
	}
	go fn()
	return true
}
func (l stubLife) Do(_ string, fn func()) bool { fn(); return true }
func (l stubLife) Hold(string) (func(), bool)  { return func() {}, true }

type stubHost struct {
	harness.Host
	life      stubLife
	terminals harness.HostTerminals
	sessions  harness.HostSessions
	clock     harness.Clock
}

func (h stubHost) Life() harness.Life               { return h.life }
func (h stubHost) Logf(string, ...any)              {}
func (h stubHost) Terminals() harness.HostTerminals { return h.terminals }
func (h stubHost) Sessions() harness.HostSessions   { return h.sessions }
func (h stubHost) Clock() harness.Clock             { return h.clock }

type fakeTerminals struct {
	harness.HostTerminals
	mu             sync.Mutex
	live           map[harness.TerminalID]bool
	adopted        []harness.TerminalID
	removedExited  []harness.TerminalID
	killed         []harness.TerminalID
	infoCols       uint16
	infoRows       uint16
	infoSupported  bool
	onRemoveExited func(harness.TerminalID)
}

func (f *fakeTerminals) Live(context.Context) map[harness.TerminalID]struct{} {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make(map[harness.TerminalID]struct{}, len(f.live))
	for t, ok := range f.live {
		if ok {
			out[t] = struct{}{}
		}
	}
	return out
}

func (f *fakeTerminals) Adopt(_ context.Context, t harness.TerminalID) {
	f.mu.Lock()
	f.adopted = append(f.adopted, t)
	f.mu.Unlock()
}

func (f *fakeTerminals) Info(_ context.Context, t harness.TerminalID) (harness.TerminalInfo, bool, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if !f.infoSupported {
		return harness.TerminalInfo{}, false, nil
	}
	return harness.TerminalInfo{Running: f.live[t], Cols: f.infoCols, Rows: f.infoRows}, true, nil
}

func (f *fakeTerminals) Kill(_ context.Context, t harness.TerminalID, _ syscall.Signal) error {
	f.mu.Lock()
	f.killed = append(f.killed, t)
	delete(f.live, t)
	f.mu.Unlock()
	return nil
}

func (f *fakeTerminals) RemoveExited(_ context.Context, t harness.TerminalID, _ harness.Exited) error {
	f.mu.Lock()
	f.removedExited = append(f.removedExited, t)
	cb := f.onRemoveExited
	f.mu.Unlock()
	if cb != nil {
		cb(t)
	}
	return nil
}

type fakeSessions struct {
	harness.HostSessions
	mu          sync.Mutex
	showing     map[harness.TerminalID]harness.SessionID
	reloaded    []harness.SessionID
	reloadErr   error
	unconfirmed []harness.SessionID
}

func (s *fakeSessions) Showing(t harness.TerminalID) (harness.SessionID, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	id, ok := s.showing[t]
	return id, ok
}

func (s *fakeSessions) Reload(id harness.SessionID, _, _ int) error {
	s.mu.Lock()
	s.reloaded = append(s.reloaded, id)
	err := s.reloadErr
	s.mu.Unlock()
	return err
}

func (s *fakeSessions) LaunchUnconfirmed(id harness.SessionID, _ string) {
	s.mu.Lock()
	s.unconfirmed = append(s.unconfirmed, id)
	s.mu.Unlock()
}

func TestSupervisorLeasesGenerationFencingConfigDriftAndQuietDrain(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	var mu sync.Mutex
	desired := Spec{Binary: "/bin/v1", Version: "1.0.0", ConfigHash: Digest("a=1")}
	quiet := false
	swapped := make(chan Spec, 4)
	var swapCount atomic.Int32

	sup := NewSupervisor(SupervisorConfig[struct{}]{
		Name:           "test-server",
		TerminalPrefix: "test-server-",
		Host:           stubHost{life: stubLife{ctx: ctx}},
		Desired: func(string) (Spec, bool) {
			mu.Lock()
			defer mu.Unlock()
			return desired, true
		},
		IsQuiet: func(*Instance[struct{}]) bool {
			mu.Lock()
			defer mu.Unlock()
			return quiet
		},
		Swap: func(inst *Instance[struct{}], target Spec, _ bool, _ any) (func(), error) {
			swapCount.Add(1)
			inst.Advance(ctx, errors.New("replaced"), target)
			inst.ClearRequested()
			swapped <- target
			return nil, nil
		},
	})

	inst := sup.Instance("p1")
	if !sup.RunsTerminal(inst.Terminal) || sup.ByTerminal(inst.Terminal) != inst {
		t.Fatalf("terminal lookup mismatch for %s", inst.Terminal)
	}

	gen1, ctx1 := inst.Advance(ctx, errors.New("init"), desired)
	if !inst.IsGen(gen1) || ctx1.Err() != nil {
		t.Fatalf("expected gen1 active")
	}

	release := inst.AcquireLease(func() { sup.ReconcileWhenQuiet("p1") })

	mu.Lock()
	desired.ConfigHash = Digest("a=2")
	quiet = true
	mu.Unlock()

	if !sup.DriftPending("p1") {
		t.Fatal("expected config-hash drift to be pending")
	}
	sup.ReconcileWhenQuiet("p1")
	if swapCount.Load() != 0 {
		t.Fatalf("swapped while lease held: count=%d", swapCount.Load())
	}

	release()
	select {
	case got := <-swapped:
		if got.ConfigHash != Digest("a=2") {
			t.Fatalf("swapped to %+v, want config hash for a=2", got)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("quiet-drain swap did not fire after lease released")
	}
	if inst.IsGen(gen1) || ctx1.Err() == nil {
		t.Fatal("old generation was not fenced/cancelled after swap")
	}
	if sup.DriftPending("p1") {
		t.Fatal("drift remained pending after converging")
	}

	mu.Lock()
	desired.Version = "1.1.0"
	quiet = false
	mu.Unlock()
	sup.ReconcileWhenQuiet("p1")
	if swapCount.Load() != 1 {
		t.Fatalf("swapped while not quiet: count=%d", swapCount.Load())
	}

	mu.Lock()
	quiet = true
	mu.Unlock()
	sup.ReconcileAllWhenQuiet()
	select {
	case got := <-swapped:
		if got.Version != "1.1.0" {
			t.Fatalf("swapped to %+v, want version 1.1.0", got)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("version drift quiet-drain swap did not fire")
	}
}

func TestSupervisorRefusalSuppressionAndConfigHashPersistence(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	path := filepath.Join(t.TempDir(), "server.config")
	if got, err := ReadConfigHash(path); err != nil || got != "" {
		t.Fatalf("missing config hash = (%q, %v), want empty", got, err)
	}
	wantHash := Digest("k=v")
	if err := WriteConfigHash(path, wantHash); err != nil {
		t.Fatal(err)
	}
	if got, err := ReadConfigHash(path); err != nil || got != wantHash {
		t.Fatalf("persisted config hash = (%q, %v), want %q", got, err, wantHash)
	}

	var attempts atomic.Int32
	settled := make(chan struct{}, 8)
	desired := Spec{Version: "2.0.0", ConfigHash: wantHash}
	var sup *Supervisor[struct{}]
	sup = NewSupervisor(SupervisorConfig[struct{}]{
		Name:           "refusal-test",
		TerminalPrefix: "refusal-",
		Host:           stubHost{life: stubLife{ctx: ctx}},
		Desired:        func(string) (Spec, bool) { return desired, true },
		IsQuiet:        func(*Instance[struct{}]) bool { return true },
		Swap: func(*Instance[struct{}], Spec, bool, any) (func(), error) {
			attempts.Add(1)
			return nil, errors.New("line 1\nbad config")
		},
		OnStateChanged: func(profile string) {
			if inst := sup.Get(profile); inst != nil {
				r := inst.Restart()
				if !r.Swapping && r.Refusal != "" {
					settled <- struct{}{}
				}
			}
		},
	})
	inst := sup.Instance("p1")
	inst.Advance(ctx, nil, Spec{Version: "1.0.0", ConfigHash: wantHash})

	sup.ReconcileWhenQuiet("p1")
	select {
	case <-settled:
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("initial refused swap did not settle")
	}
	if r := inst.Restart(); r.Refusal != "bad config" || sup.DriftPending("p1") {
		t.Fatalf("refusal state = %+v, driftPending=%v, want suppressed bad config", r, sup.DriftPending("p1"))
	}
	sup.ReconcileWhenQuiet("p1")
	if attempts.Load() != 1 {
		t.Fatalf("reconcile retried refused target %d times, want 1", attempts.Load())
	}
	if !sup.RequestRestart("p1", false) {
		t.Fatal("RequestRestart returned false")
	}
	select {
	case <-settled:
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("explicit RequestRestart swap did not settle")
	}
	if attempts.Load() != 2 {
		t.Fatalf("explicit RequestRestart attempts = %d, want 2", attempts.Load())
	}
}

func TestSupervisorEnsureCooldownTerminalExitedIdleReapAndReload(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	clock := stepclock.New()
	terms := &fakeTerminals{
		live:          map[harness.TerminalID]bool{},
		infoSupported: true,
		infoCols:      100,
		infoRows:      40,
	}
	sess := &fakeSessions{
		showing: map[harness.TerminalID]harness.SessionID{"view-1": "s-1"},
	}
	host := stubHost{life: stubLife{ctx: ctx}, terminals: terms, sessions: sess, clock: clock}

	type state struct{ id string }
	var needed atomic.Bool
	needed.Store(true)
	stoppedIdle := make(chan string, 2)
	exitedAfter := make(chan bool, 2)

	sup := NewSupervisor(SupervisorConfig[*state]{
		Name:           "lifecycle-test",
		TerminalPrefix: "life-",
		Host:           host,
		Terminals:      terms,
		Clock:          clock,
		StartTimeout:   5 * time.Second,
		StartCooldown:  10 * time.Second,
		PollInterval:   time.Millisecond,
		NewState:       func(inst *Instance[*state]) *state { return &state{id: inst.Profile} },
		IsNeeded:       func(*Instance[*state]) bool { return needed.Load() },
		StopIdle: func(_ context.Context, inst *Instance[*state]) error {
			terms.mu.Lock()
			delete(terms.live, inst.Terminal)
			terms.mu.Unlock()
			inst.Clear(nil)
			stoppedIdle <- inst.Profile
			return nil
		},
		OnExit: func(_ context.Context, inst *Instance[*state]) func() {
			inst.Clear(errors.New("exited"))
			return func() {
				locked := inst.EnsureMu.TryLock()
				if locked {
					inst.EnsureMu.Unlock()
				}
				exitedAfter <- locked
				ReloadTerminals(host, "lifecycle-test", []harness.TerminalID{"view-1"}, "server exited")
			}
		},
	})

	startFails := true
	errCooldown := errors.New("in cooldown")
	_, _, err := sup.Ensure(ctx, "p1", EnsureOps[*state]{
		Start: func(_ context.Context, inst *Instance[*state]) error {
			terms.mu.Lock()
			terms.live[inst.Terminal] = !startFails
			terms.mu.Unlock()
			return nil
		},
		Probe: func(context.Context, *Instance[*state]) (bool, error) {
			return false, errors.New("connection refused")
		},
		FormatCooldown: func(*Instance[*state], time.Duration, error) error { return errCooldown },
	})
	if err == nil {
		t.Fatal("Ensure succeeded when server exited before answering")
	}

	_, _, err = sup.Ensure(ctx, "p1", EnsureOps[*state]{
		Start:          func(context.Context, *Instance[*state]) error { t.Fatal("Start ran during cooldown"); return nil },
		Probe:          func(context.Context, *Instance[*state]) (bool, error) { return true, nil },
		FormatCooldown: func(*Instance[*state], time.Duration, error) error { return errCooldown },
	})
	if !errors.Is(err, errCooldown) {
		t.Fatalf("Ensure during cooldown = %v, want errCooldown", err)
	}

	clock.Advance(11 * time.Second)
	startFails = false
	probes := 0
	inst, release, err := sup.Ensure(ctx, "p1", EnsureOps[*state]{
		Start: func(_ context.Context, inst *Instance[*state]) error {
			terms.mu.Lock()
			terms.live[inst.Terminal] = true
			terms.mu.Unlock()
			return nil
		},
		Probe: func(_ context.Context, inst *Instance[*state]) (bool, error) {
			probes++
			if probes < 2 {
				return false, errors.New("not ready yet")
			}
			inst.Connect(nil, Spec{Version: "1.0"})
			return true, nil
		},
		AcquireLease: true,
	})
	if err != nil {
		t.Fatalf("Ensure after cooldown: %v", err)
	}
	if probes != 2 || !inst.HasLeases() || inst.State.id != "p1" {
		t.Fatalf("post-Ensure state: probes=%d hasLeases=%v state=%+v", probes, inst.HasLeases(), inst.State)
	}

	needed.Store(false)
	sup.ReleaseIfIdle("p1")
	select {
	case p := <-stoppedIdle:
		t.Fatalf("stopped idle server %s while lease was still held", p)
	default:
	}

	release()
	select {
	case p := <-stoppedIdle:
		if p != "p1" {
			t.Fatalf("stoppedIdle profile = %q, want p1", p)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("releasing last lease did not trigger idle stop")
	}

	sig := inst.ExitSignal()
	terms.mu.Lock()
	delete(terms.live, inst.Terminal)
	terms.mu.Unlock()
	sup.TerminalExited(inst.Terminal, harness.Exited{})
	select {
	case <-sig:
	default:
		t.Fatal("TerminalExited did not close ExitSignal")
	}
	select {
	case unlocked := <-exitedAfter:
		if !unlocked {
			t.Fatal("OnExit after-hook ran while EnsureMu was still locked")
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("OnExit after-hook did not run")
	}
	sess.mu.Lock()
	reloaded := append([]harness.SessionID(nil), sess.reloaded...)
	sess.mu.Unlock()
	if len(reloaded) != 1 || reloaded[0] != "s-1" {
		t.Fatalf("ReloadTerminals reloaded %v, want [s-1]", reloaded)
	}
}

func TestSupervisorConcurrentAcquireLeaseVsReconcileAndRequestRestartRaceSafety(t *testing.T) {
	t.Run("lease-acquired-between-reconcile-and-swap-defers-until-released", func(t *testing.T) {
		ctx, cancel := context.WithCancel(context.Background())
		t.Cleanup(cancel)

		prepareEntered := make(chan struct{})
		prepareRelease := make(chan struct{})
		var prepareCalls atomic.Int32
		swapped := make(chan Spec, 4)

		var lifeWG sync.WaitGroup
		desired := Spec{Version: "2.0.0"}
		sup := NewSupervisor(SupervisorConfig[struct{}]{
			Name:           "toctou-test",
			TerminalPrefix: "toctou-",
			Host:           stubHost{life: stubLife{ctx: ctx, wg: &lifeWG}},
			Desired:        func(string) (Spec, bool) { return desired, true },
			IsQuiet:        func(*Instance[struct{}]) bool { return true },
			PrepareSwap: func(*Instance[struct{}], Spec, bool) (any, error) {
				if prepareCalls.Add(1) == 1 {
					close(prepareEntered)
					<-prepareRelease
				}
				return nil, nil
			},
			Swap: func(inst *Instance[struct{}], target Spec, now bool, _ any) (func(), error) {
				if !now && inst.HasLeases() {
					t.Error("quiet swap ran while a lease was held")
				}
				inst.Advance(ctx, nil, target)
				inst.ClearRequested()
				swapped <- target
				return nil, nil
			},
		})
		inst := sup.Instance("p1")
		inst.Advance(ctx, nil, Spec{Version: "1.0.0"})

		sup.ReconcileWhenQuiet("p1")
		<-prepareEntered

		release := sup.AcquireLease("p1")
		close(prepareRelease)
		lifeWG.Wait()

		select {
		case got := <-swapped:
			t.Fatalf("swap executed %+v while lease was held across TOCTOU window", got)
		default:
		}

		release()
		select {
		case got := <-swapped:
			if got.Version != "2.0.0" {
				t.Fatalf("deferred swap target = %+v, want 2.0.0", got)
			}
		case <-time.After(fakeagent.HangGuard):
			t.Fatal("deferred swap never converged after lease release")
		}
		lifeWG.Wait()
	})

	t.Run("is-quiet-flips-false-during-prepare-defers-and-rechecks-without-dropping-swap", func(t *testing.T) {
		ctx, cancel := context.WithCancel(context.Background())
		t.Cleanup(cancel)

		var lifeWG sync.WaitGroup
		var quiet atomic.Bool
		quiet.Store(true)
		prepareEntered := make(chan struct{})
		prepareRelease := make(chan struct{})
		var prepareCalls atomic.Int32
		swapped := make(chan Spec, 2)

		desired := Spec{Version: "2.0.0"}
		sup := NewSupervisor(SupervisorConfig[struct{}]{
			Name:           "quiet-flip-test",
			TerminalPrefix: "quiet-",
			Host:           stubHost{life: stubLife{ctx: ctx, wg: &lifeWG}},
			Desired:        func(string) (Spec, bool) { return desired, true },
			IsQuiet:        func(*Instance[struct{}]) bool { return quiet.Load() },
			PrepareSwap: func(*Instance[struct{}], Spec, bool) (any, error) {
				if prepareCalls.Add(1) == 1 {
					close(prepareEntered)
					<-prepareRelease
				}
				return nil, nil
			},
			Swap: func(inst *Instance[struct{}], target Spec, _ bool, _ any) (func(), error) {
				inst.Advance(ctx, nil, target)
				inst.ClearRequested()
				swapped <- target
				return nil, nil
			},
		})
		inst := sup.Instance("p1")
		inst.Advance(ctx, nil, Spec{Version: "1.0.0"})

		sup.ReconcileWhenQuiet("p1")
		<-prepareEntered

		quiet.Store(false)
		close(prepareRelease)
		lifeWG.Wait()

		select {
		case got := <-swapped:
			t.Fatalf("swap executed %+v while server was not quiet", got)
		default:
		}

		quiet.Store(true)
		sup.ReconcileWhenQuiet("p1")
		select {
		case got := <-swapped:
			if got.Version != "2.0.0" {
				t.Fatalf("deferred quiet swap target = %+v, want 2.0.0", got)
			}
		case <-time.After(fakeagent.HangGuard):
			t.Fatal("swap never executed after server became quiet again")
		}
		lifeWG.Wait()
	})

	t.Run("acquire-lease-waits-while-swap-is-actively-draining", func(t *testing.T) {
		ctx, cancel := context.WithCancel(context.Background())
		t.Cleanup(cancel)

		swapEntered := make(chan struct{})
		swapRelease := make(chan struct{})
		swapDone := make(chan struct{})

		desired := Spec{Version: "2.0.0"}
		sup := NewSupervisor(SupervisorConfig[struct{}]{
			Name:           "drain-gate-test",
			TerminalPrefix: "drain-",
			Host:           stubHost{life: stubLife{ctx: ctx}},
			Desired:        func(string) (Spec, bool) { return desired, true },
			IsQuiet:        func(*Instance[struct{}]) bool { return true },
			Swap: func(inst *Instance[struct{}], target Spec, now bool, _ any) (func(), error) {
				close(swapEntered)
				<-swapRelease
				if !now && inst.HasLeases() {
					t.Error("lease slipped in while swap was actively draining")
				}
				inst.Advance(ctx, nil, target)
				inst.ClearRequested()
				close(swapDone)
				return nil, nil
			},
		})
		inst := sup.Instance("p1")
		inst.Advance(ctx, nil, Spec{Version: "1.0.0"})

		sup.ReconcileWhenQuiet("p1")
		<-swapEntered

		if _, ok := inst.TryAcquireLease(nil); ok {
			t.Fatal("TryAcquireLease succeeded while swap was draining")
		}

		acquired := make(chan func(), 1)
		go func() {
			acquired <- sup.AcquireLease("p1")
		}()

		select {
		case <-acquired:
			t.Fatal("AcquireLease returned while swap was still draining")
		default:
		}

		close(swapRelease)
		<-swapDone
		select {
		case release := <-acquired:
			release()
		case <-time.After(fakeagent.HangGuard):
			t.Fatal("AcquireLease did not unblock after swap finished draining")
		}
	})

	t.Run("high-concurrency-leases-and-restarts-never-violate-quiet-invariant", func(t *testing.T) {
		ctx, cancel := context.WithCancel(context.Background())
		t.Cleanup(cancel)

		var lifeWG sync.WaitGroup
		var mu sync.Mutex
		ver := 1
		var violations atomic.Int32
		var swaps atomic.Int32

		sup := NewSupervisor(SupervisorConfig[struct{}]{
			Name:           "race-test",
			TerminalPrefix: "race-",
			Host:           stubHost{life: stubLife{ctx: ctx, wg: &lifeWG}},
			Desired: func(string) (Spec, bool) {
				mu.Lock()
				defer mu.Unlock()
				return Spec{Version: string(rune('a' + (ver % 26))), ConfigHash: Digest(string(rune(ver)))}, true
			},
			IsQuiet: func(*Instance[struct{}]) bool { return true },
			Swap: func(inst *Instance[struct{}], target Spec, now bool, _ any) (func(), error) {
				if !now && inst.HasLeases() {
					violations.Add(1)
				}
				swaps.Add(1)
				inst.Advance(ctx, nil, target)
				inst.ClearRequested()
				return nil, nil
			},
		})
		inst := sup.Instance("p1")
		inst.Advance(ctx, nil, Spec{Version: "a", ConfigHash: Digest("0")})

		var wg sync.WaitGroup
		for range 8 {
			wg.Add(1)
			go func() {
				defer wg.Done()
				for range 40 {
					release := sup.AcquireLease("p1")
					_ = sup.DriftPending("p1")
					release()
				}
			}()
		}
		for range 4 {
			wg.Add(1)
			go func() {
				defer wg.Done()
				for range 30 {
					mu.Lock()
					ver++
					mu.Unlock()
					sup.ReconcileWhenQuiet("p1")
					sup.RequestRestart("p1", false)
				}
			}()
		}
		wg.Wait()

		mu.Lock()
		ver++
		mu.Unlock()
		sup.RequestRestart("p1", true)
		lifeWG.Wait()

		if got := violations.Load(); got != 0 {
			t.Fatalf("detected %d quiet swaps while a lease was held", got)
		}
		if swaps.Load() == 0 {
			t.Fatal("expected at least one swap to execute")
		}
	})
}

func TestRunSubprocessSetpgidPollAndGracefulStop(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	dir := t.TempDir()
	readyFile := filepath.Join(dir, "ready")
	cmd := exec.Command("/bin/sh", "-c", "printf 'ok\n' > \"$1\"; exec sleep 60", "sh", readyFile)
	err := RunSubprocess(ctx, cmd, SubprocessConfig{
		Host:         stubHost{life: stubLife{ctx: ctx}},
		WaitName:     "testSubproc",
		StartTimeout: 5 * time.Second,
		StopGrace:    2 * time.Second,
		PollInterval: 5 * time.Millisecond,
		Poll: func(context.Context) (bool, error) {
			data, err := os.ReadFile(readyFile)
			return err == nil && len(data) > 0, err
		},
	})
	if err != nil {
		t.Fatalf("RunSubprocess = %v, want nil", err)
	}
}

func TestPollReadyReturnsProbeErrorWhenReadyIsTrue(t *testing.T) {
	ctx := context.Background()
	sup := NewSupervisor(SupervisorConfig[struct{}]{
		Name:      "test",
		Host:      stubHost{life: stubLife{ctx: ctx}},
		Terminals: &fakeTerminals{},
	})
	inst := sup.Instance("p1")
	want := errors.New("server stopping")
	got := sup.PollReady(
		ctx,
		inst,
		time.Second,
		func() (bool, error) { return true, want },
		func(err error) error { return fmt.Errorf("unexpected exit: %w", err) },
		func(err error) error { return fmt.Errorf("unexpected timeout: %w", err) },
	)
	if !errors.Is(got, want) {
		t.Fatalf("PollReady = %v, want %v", got, want)
	}
}

func TestRunSubprocessOnTimeoutReceivesDeadlineExceededWhenPollReturnsNilErr(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	cmd := exec.Command("/bin/sh", "-c", "exec sleep 60")
	var gotLastErr error
	err := RunSubprocess(ctx, cmd, SubprocessConfig{
		Host:         stubHost{life: stubLife{ctx: ctx}},
		WaitName:     "testSubprocTimeout",
		StartTimeout: 25 * time.Millisecond,
		StopGrace:    time.Second,
		PollInterval: 5 * time.Millisecond,
		Poll: func(context.Context) (bool, error) {
			return false, nil
		},
		OnTimeout: func(lastErr error) error {
			gotLastErr = lastErr
			return fmt.Errorf("timed out: %w", lastErr)
		},
	})
	if !errors.Is(gotLastErr, context.DeadlineExceeded) {
		t.Fatalf("OnTimeout received %v, want context.DeadlineExceeded", gotLastErr)
	}
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("RunSubprocess = %v, want wrapped context.DeadlineExceeded", err)
	}
}
