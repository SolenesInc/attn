package daemon

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bridge/memnet"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/who"
)

type WireDaemon struct {
	d       *Daemon
	stopped chan error
}

func AgentAttributionSpans(ops []attndoc.Op) [][2]int {
	var sidecar blockSidecarState
	updateSidecarForOps(&sidecar, ops, livedoc.Edit{ID: "e1", Author: livedoc.Author{Kind: livedoc.AuthorAgent}})
	spans := make([][2]int, len(sidecar.Spans))
	for i, s := range sidecar.Spans {
		spans[i] = [2]int{s.Start, s.End}
	}
	return spans
}

func (w *WireDaemon) Harnesses() []harness.Harness { return w.d.harnesses() }

const ModuleProgramLineMax = moduleProgramLineMax

func StartWireDaemonWithTerminals(socketPath string, unix, ws, diag net.Listener, terminals *testworld.Terminals, nativeWatch bool, clock *stepclock.Clock, gardenClock func() time.Time, bridgeDialer func(context.Context, string, string) (net.Conn, error)) (*WireDaemon, error) {
	d := New(socketPath)
	d.outpost.listen = func(string, string) (net.Listener, error) { return memnet.Listen(), nil }
	if bridgeDialer != nil {
		d.outposts.remote = func(row store.Machine) outpostRemote {
			return &wireOutpostSSH{Client: outpostssh.For(row.Destination, "", "default"), dial: bridgeDialer, build: d.bridgeIdentity().Build}
		}
	}
	d.notebookSyncWatch = nativeWatch
	d.clock = clock
	d.vitals = machinevitals.New(clock)
	if gardenClock != nil {
		d.gardenNow = gardenClock
	}
	d.harnessHostBinary = os.Getenv("ATTN_TEST_PTY_HOST")
	switch onHost := os.Getenv("ATTN_TEST_WIRE_ON_PTY_HOST") != ""; {
	case terminals != nil:
		d.ptyBackend = terminals
	case os.Getenv("ATTN_PTY_HOST_BINARY") != "":
	case onHost && nativeWatch:
		shared, err := ptybackend.NewSharedHost(ptybackend.WorkerBackendConfig{
			DataRoot:         filepath.Dir(socketPath),
			DaemonInstanceID: "wire-shared-host",
			BinaryPath:       os.Getenv("ATTN_TEST_PTY_HOST"),
			Logf:             d.logf,
		})
		if err != nil {
			return nil, err
		}
		d.ptyBackend = shared
	default:
		d.ptyBackend = testworld.NewInProcessPTY(pty.NewManagerWithClock(d.logf, clock))
	}
	if terminals != nil || !nativeWatch {
		d.listenAgentSocket = listenAgentSocketInMemory
		if terminals != nil {
			d.listenAgentSocket = terminals.ListenAgentSocket
		}
		d.fsWatch = func(*stepclock.Clock, string, string, func([]string)) (*notebook.Watcher, error) { return nil, nil }
		d.folderWatch = func(*stepclock.Clock, string, func(), func(error)) *notebook.FolderWatcher { return nil }
	}
	d.listener = unix
	d.httpListener = ws
	d.diagListener = diag
	w := &WireDaemon{d: d, stopped: make(chan error, 1)}
	go func() { w.stopped <- d.Start() }()
	select {
	case <-d.Started():
		return w, nil
	case err := <-w.stopped:
		if d.store == nil {
			return nil, err
		}
		return nil, errors.Join(err, d.store.Close())
	}
}

func listenAgentSocketInMemory(string) (net.Listener, error) { return memnet.Listen(), nil }

func (w *WireDaemon) ReopenWithZeroAdmission(session protocol.SessionID) error {
	_, err := w.d.reopenSessionRuntime(sessionReopenPlan{SessionID: session})
	return err
}

func (w *WireDaemon) ReopenWithAnotherSessionsAdmission(session, other protocol.SessionID) error {
	admission, err := w.d.admitSessionDirectory(context.Background(), other, "")
	if err != nil {
		return err
	}
	_, err = w.d.reopenSessionRuntime(sessionReopenPlan{SessionID: session, Start: admission})
	return err
}

func (w *WireDaemon) Stop() error {
	w.d.Stop()
	w.d.modulePrograms().live.Wait()
	return errors.Join(<-w.stopped, w.d.store.Close())
}

func (w *WireDaemon) UseOutpostSSH(remote outpostRemote) {
	w.d.outposts.remote = func(store.Machine) outpostRemote { return remote }
}

const BridgeCall = bridgeCall

const RoutedPickWithin = routedPickWithin

const (
	BracketedPasteGrace      = bracketedPasteGrace
	BracketedPasteGraceTimer = bracketedPasteGraceTimer
)
const BridgeCallRecovery = bridgeCallRecovery
const BridgeCallCopy = bridgeCallCopy

const AutomationScheduleTick = defaultAutomationScheduleInterval

const (
	BackupInterval = backupInterval
	BackupTimer    = backupTimer
)

func (w *WireDaemon) UseBridgeDialer(dial func(ctx context.Context, network, address string) (net.Conn, error)) {
	w.d.outposts.remote = func(row store.Machine) outpostRemote {
		return &wireOutpostSSH{Client: outpostssh.For(row.Destination, "", "default"), dial: dial, build: w.d.bridgeIdentity().Build}
	}
}

type wireOutpostSSH struct {
	*outpostssh.Client
	dial  func(context.Context, string, string) (net.Conn, error)
	build bridge.Build
}

func (s *wireOutpostSSH) EnsureMaster(context.Context) error { return nil }
func (s *wireOutpostSSH) ExitMaster(context.Context) error   { return nil }
func (s *wireOutpostSSH) Probe(context.Context) (outpostssh.Probe, error) {
	return outpostssh.Probe{Platform: "linux/amd64", Build: &s.build}, nil
}
func (s *wireOutpostSSH) Bridge(ctx context.Context) (net.Conn, error) {
	return s.dial(ctx, "ssh", s.Destination)
}
func (s *wireOutpostSSH) Stage(context.Context, outpostbuild.Binaries, bridge.Build, func(string)) error {
	return nil
}
func (s *wireOutpostSSH) Switch(context.Context, outpostbuild.Binaries, bridge.Build, bool, *outpostssh.Pusher) error {
	return nil
}
func (s *wireOutpostSSH) StopDaemon(context.Context) error              { return nil }
func (s *wireOutpostSSH) Remove(context.Context, enrollment.Home) error { return nil }

func UseShippedPasteGap(t testing.TB) {
	sessionmonitor.SubmitDelay = shippedSessionInputSubmitDelay
	t.Cleanup(func() { sessionmonitor.SubmitDelay = 0 })
}

func ShortenInputPlacementWindow(t testing.TB) {
	shipped := sessionmonitor.InputPlacementWindow
	sessionmonitor.InputPlacementWindow = 200 * time.Millisecond
	t.Cleanup(func() { sessionmonitor.InputPlacementWindow = shipped })
}

func (w *WireDaemon) MonitorLastAssistant(ctx context.Context, session protocol.SessionID) (string, error) {
	answer, err := Call[protocol.MonitorLastAssistantResult](ctx, w.d.router(), protocol.MonitorLastAssistantMessage{Cmd: protocol.CmdMonitorLastAssistant, SessionID: session})
	return answer.Text, err
}

func (w *WireDaemon) SetPluginEnabledWithoutWSClients(name string, enabled bool) error {
	if w.d.wsHub.hasClients() {
		return errors.New("expected zero connected WebSocket clients")
	}
	return w.d.setPluginEnabled(name, enabled)
}

type CheckoutCoordHarness struct {
	d *Daemon
}

func NewCheckoutCoordHarness(t testing.TB, dir string) *CheckoutCoordHarness {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, "home.db"))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)
	d.installEnrollmentLocked(enrollment.Status{Role: enrollment.RoleHome})
	d.home.Start(d)
	return &CheckoutCoordHarness{d: d}
}

func CanonicalizeLocalPath(path string) string {
	return localMachine().canonicalize(path).path
}

func (h *CheckoutCoordHarness) DefaultProfileID(t testing.TB) string {
	t.Helper()
	profiles, err := h.d.store.ListProfiles(false)
	if err != nil || len(profiles) == 0 {
		t.Fatalf("ListProfiles: %v, len=%d", err, len(profiles))
	}
	return profiles[0].ID
}

func (h *CheckoutCoordHarness) AddSession(s *protocol.Session) {
	h.d.store.Add(s, s.Label)
}

func (h *CheckoutCoordHarness) BeginSavingAndClaimLeftover(row store.SavedCheckout) error {
	if err := h.d.store.BeginSavingCheckout(row, time.Now()); err != nil {
		return err
	}
	h.d.checkoutCoord.claimLeftovers([]store.SavedCheckout{row})
	return nil
}

func (h *CheckoutCoordHarness) SettleLeftover(generation string) {
	h.d.checkoutCoord.leftoverSettled(generation)
}

func (h *CheckoutCoordHarness) CheckFinishedCheckout(path string, allowInFlight bool) (bool, error) {
	err := h.d.checkFinishedCheckout(path, allowInFlight)
	var unfinished *unfinishedCheckoutError
	return errors.As(err, &unfinished), err
}

func (h *CheckoutCoordHarness) AcquireCreatingLease(ctx context.Context, path, mainRepo, branch string) (func(), error) {
	lease, err := h.d.checkoutCoord.acquireExclusive(ctx, checkoutKey{
		path:     path,
		mainRepo: mainRepo,
		branch:   branch,
	}, checkoutLeaseCreating)
	if err != nil {
		return nil, err
	}
	return lease.release, nil
}

func (h *CheckoutCoordHarness) RemoveAutomationRunWorktree(run store.AutomationRun) error {
	return h.d.removeAutomationRunWorktree(run)
}

func (h *CheckoutCoordHarness) DeleteWorktree(path, requester string) (isInUse bool, err error) {
	err = h.d.doDeleteWorktree(path, deleteWorktreeOptions{Requester: requester})
	var delErr *deleteWorktreeError
	if errors.As(err, &delErr) && delErr.kind == deleteWorktreeFailureInUse {
		return true, err
	}
	return false, err
}

func (h *CheckoutCoordHarness) WriteDelegationOwner(path, token string) error {
	return h.d.writeDelegationWorktreeOwner(path, token)
}

func (h *CheckoutCoordHarness) RemoveDroppedLaunchWorktree(id protocol.SessionID, mainRepo, planned, branch string) {
	h.d.removeDroppedLaunchWorktree(id, &launchWorktree{
		MainRepo: mainRepo,
		Planned:  planned,
		Branch:   branch,
	}, "")
}

func VerifyCheckoutKeyMergeCoversBothPaths(wtA, wtB, wtC, repo string) error {
	base := normalizeCheckoutKey(checkoutKey{path: wtA, mainRepo: repo, branch: "feat-a"})
	merged := base.merge(checkoutKey{path: wtB, mainRepo: repo, branch: "feat-b"})
	if merged.path != wtB || merged.extraPath != wtA || merged.branch != "feat-b" {
		return fmt.Errorf("merged = %+v, want path=%s extraPath=%s branch=feat-b", merged, wtB, wtA)
	}
	for _, probe := range []string{wtA, filepath.Join(wtA, "sub"), wtB, filepath.Join(wtB, "sub")} {
		if _, ok := merged.coversPath(probe); !ok {
			return fmt.Errorf("merged key does not cover %s", probe)
		}
		if !merged.conflicts(checkoutKey{path: probe}) {
			return fmt.Errorf("merged key does not conflict with %s", probe)
		}
	}
	if merged.conflicts(checkoutKey{path: wtC}) {
		return fmt.Errorf("merged key unexpectedly conflicts with unrelated path %s", wtC)
	}
	return nil
}

type stubChatAdapter struct {
	harness.ChatAdapter
	recovered chan harness.RecoverPoint
}

func (s *stubChatAdapter) Recover(_ context.Context, point harness.RecoverPoint) {
	s.recovered <- point
}

type stubTermAdapter struct {
	harness.Adapter
	recovered chan harness.RecoverPoint
}

func (s *stubTermAdapter) Recover(_ context.Context, point harness.RecoverPoint) {
	s.recovered <- point
}

func VerifyHomeHoldAndResumeLifecycle(t testing.TB, dir string) {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, "home.db"))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })

	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)
	d.initBrout()
	d.installEnrollmentLocked(enrollment.Status{Role: enrollment.RoleHome})
	d.home.Start(d)
	d.life.Go("testJobQueueRole", func() {
		for {
			select {
			case <-d.life.Done():
				return
			case settled := <-d.jobQueueRoleChanged:
				if settled != nil {
					close(settled)
				}
			}
		}
	})

	chatAdapter := &stubChatAdapter{recovered: make(chan harness.RecoverPoint, 4)}
	termAdapter := &stubTermAdapter{recovered: make(chan harness.RecoverPoint, 4)}
	d.builtins = []harness.Harness{
		{ID: "stub-chat", Chat: chatAdapter, Terminal: termAdapter},
	}

	runCtx, runCancel := context.WithCancel(d.life.Context())
	done := make(chan struct{})
	go func() {
		<-runCtx.Done()
		close(done)
	}()
	d.notebookSync.mu.Lock()
	d.notebookSync.run = &notebookSyncRun{
		home:   "home-1",
		isHome: true,
		peers:  []string{"outpost-1"},
		ctx:    runCtx,
		cancel: runCancel,
		done:   done,
	}
	d.notebookSync.mu.Unlock()

	ps := d.modulePrograms()
	progKey := programKey{profile: "p1", module: "mod1", program: "tick"}
	every := &everyProgram{
		timer: d.clock.AfterFunc(moduleProgramEveryTimer, time.Hour, func() {}),
	}
	ps.mu.Lock()
	ps.keys[progKey.child()] = progKey
	ps.every[progKey] = every
	ps.mu.Unlock()

	if _, err := st.PutInbox(inbox.Item{
		ID:   "held-mail-1",
		To:   who.ToSession("s1"),
		Kind: inbox.Notice,
		Text: "do not deliver while held",
	}, time.Now()); err != nil {
		t.Fatalf("PutInbox: %v", err)
	}

	d.holdForMove("move-nb-hold")

	select {
	case <-done:
	default:
		t.Fatal("Home.Hold returned before notebook sync run drained")
	}
	if runCtx.Err() == nil {
		t.Fatal("Home.Hold did not cancel active notebook sync run")
	}
	d.notebookSync.mu.Lock()
	remaining := d.notebookSync.run
	d.notebookSync.mu.Unlock()
	if remaining != nil {
		t.Fatal("Home.Hold left notebookSync.run active")
	}
	if state, _ := d.notebookSyncSettings(); state != "off" {
		t.Fatalf("notebookSyncSettings() state = %q after Home.Hold, want off", state)
	}

	ps.mu.Lock()
	progStopped := every.stopped && every.timer == nil && ps.every[progKey] == nil
	ps.mu.Unlock()
	if !progStopped {
		t.Fatal("Home.Hold did not stop active module program")
	}

	receipt, err := d.deliverInbox(who.ToSession("s1"))
	if err != nil {
		t.Fatalf("deliverInbox while held returned error: %v", err)
	}
	if !strings.Contains(receipt.Detail, homeHeldReason) {
		t.Fatalf("deliverInbox while held detail = %q, want %q", receipt.Detail, homeHeldReason)
	}
	wake := d.lockMailboxWake(who.ToSession("s1"))
	mailboxReceipt, mailboxErr := d.deliverMailboxLocked(who.ToSession("s1"), wake)
	wake.gate.unlock()
	if mailboxErr != nil || mailboxReceipt.Detail != "" {
		t.Fatalf("deliverMailboxLocked while held = (%+v, %v), want zero receipt and nil error", mailboxReceipt, mailboxErr)
	}
	if _, err := d.ringSession("s1", true); err != nil {
		t.Fatalf("ringSession while held returned error: %v", err)
	}
	if _, err := d.runModuleStart(context.Background(), command.Caller{}, command.ModuleStartArgs{Module: "mod1"}); err == nil || !strings.Contains(err.Error(), homeHeldReason) {
		t.Fatalf("runModuleStart while held = %v, want refusal mentioning %q", err, homeHeldReason)
	}
	if _, err := d.runModuleStop(context.Background(), command.Caller{}, command.ModuleStopArgs{Module: "mod1"}); err == nil || !strings.Contains(err.Error(), homeHeldReason) {
		t.Fatalf("runModuleStop while held = %v, want refusal mentioning %q", err, homeHeldReason)
	}
	if _, err := d.writeModuleData(command.Caller{}, "mod1", []string{"k"}, "v"); err == nil || !strings.Contains(err.Error(), homeHeldReason) {
		t.Fatalf("writeModuleData while held = %v, want refusal mentioning %q", err, homeHeldReason)
	}
	if _, err := d.store.CreateUpdateRun("fenced-probe-while-held", "fleet", string(protocol.UpdatePhaseStaging), "", time.Now()); err == nil {
		t.Fatal("CreateUpdateRun succeeded while home was held and fenced, want rejection")
	}

	d.recoverHarnesses(context.Background(), harness.RecoverProcesses)
	select {
	case pt := <-chatAdapter.recovered:
		t.Fatalf("recoverHarnesses ran ChatAdapter.Recover(%v) while home was held", pt)
	default:
	}
	select {
	case pt := <-termAdapter.recovered:
		if pt != harness.RecoverProcesses {
			t.Fatalf("terminal adapter got %v, want RecoverProcesses", pt)
		}
	default:
		t.Fatal("recoverHarnesses did not run non-chat Terminal adapter while home was held")
	}

	canceledCtx, cancel := context.WithCancel(context.Background())
	cancel()
	if d.home.WaitActive(canceledCtx) {
		t.Fatal("Home.WaitActive returned true on canceled context while held")
	}

	waitDone := make(chan error, 1)
	go func() {
		if !d.home.WaitActive(context.Background()) {
			waitDone <- errors.New("WaitActive returned false unexpectedly")
			return
		}
		_, err := d.store.CreateUpdateRun("fenced-probe-after-resume", "fleet", string(protocol.UpdatePhaseStaging), "", time.Now())
		waitDone <- err
	}()
	select {
	case err := <-waitDone:
		t.Fatalf("Home.WaitActive unblocked before Home.Resume (err=%v)", err)
	default:
	}

	d.releaseMoveHold()

	select {
	case err := <-waitDone:
		if err != nil {
			t.Fatalf("store write immediately after Home.WaitActive woke failed: %v", err)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("Home.WaitActive did not wake on Home.Resume")
	}
	select {
	case pt := <-chatAdapter.recovered:
		if pt != harness.RecoverProcesses {
			t.Fatalf("Home.Resume recovered chat with %v, want RecoverProcesses", pt)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("Home.Resume did not recover deferred ChatAdapter")
	}
}
