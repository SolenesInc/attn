package server

import (
	"context"
	"errors"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
)

type stubLife struct{ ctx context.Context }

func (l stubLife) Context() context.Context    { return l.ctx }
func (l stubLife) Go(_ string, fn func()) bool { go fn(); return true }
func (l stubLife) Do(_ string, fn func()) bool { fn(); return true }
func (l stubLife) Hold(string) (func(), bool)  { return func() {}, true }

type stubHost struct {
	harness.Host
	life stubLife
}

func (h stubHost) Life() harness.Life  { return h.life }
func (h stubHost) Logf(string, ...any) {}

func TestSupervisorLeasesGenerationFencingConfigDriftAndQuietDrain(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	var mu sync.Mutex
	desired := Spec{Binary: "/bin/v1", Version: "1.0.0", ConfigHash: Digest("a=1")}
	quiet := false
	swapped := make(chan Spec, 4)
	var swapCount atomic.Int32

	sup := NewSupervisor(SupervisorConfig{
		Name:           "test-server",
		TerminalPrefix: "test-server-",
		Host:           stubHost{life: stubLife{ctx: ctx}},
		Desired: func(string) (Spec, bool) {
			mu.Lock()
			defer mu.Unlock()
			return desired, true
		},
		IsQuiet: func(*Instance) bool {
			mu.Lock()
			defer mu.Unlock()
			return quiet
		},
		Swap: func(inst *Instance, target Spec, _ bool) error {
			swapCount.Add(1)
			inst.Advance(ctx, errors.New("replaced"), target)
			inst.ClearRequested()
			swapped <- target
			return nil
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
	var sup *Supervisor
	sup = NewSupervisor(SupervisorConfig{
		Name:           "refusal-test",
		TerminalPrefix: "refusal-",
		Host:           stubHost{life: stubLife{ctx: ctx}},
		Desired:        func(string) (Spec, bool) { return desired, true },
		IsQuiet:        func(*Instance) bool { return true },
		Swap: func(*Instance, Spec, bool) error {
			attempts.Add(1)
			return errors.New("line 1\nbad config")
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
