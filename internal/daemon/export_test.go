package daemon

import (
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/bridge/memnet"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/prreadiness"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func AgentAttributionSpans(ops []attndoc.Op) [][2]int {
	var sidecar blockSidecarState
	updateSidecarForOps(&sidecar, ops, livedoc.Edit{ID: "e1", Author: livedoc.Author{Kind: livedoc.AuthorAgent}})
	spans := make([][2]int, len(sidecar.Spans))
	for i, s := range sidecar.Spans {
		spans[i] = [2]int{s.Start, s.End}
	}
	return spans
}

// RegisteredHarnesses is every harness a daemon registers: the built-in ones, and one a plugin registers with driver,
// its driver.register parameters.
func RegisteredHarnesses(t testing.TB, socketPath, plugin, driver string) []harness.Harness {
	t.Helper()
	d := NewForTesting(t, socketPath)
	d.installEnrollmentLocked(enrollment.Status{Role: enrollment.RoleHome})
	d.store.SetSetting(setting.ChatAgentsEnabled.Key, "true")
	d.store.SetSetting(setting.AttnxChatEnabled.Key, "true")
	d.store.SetSetting(setting.OpenCodeTerminalEnabled.Key, "true")
	if _, err := d.loginEnv.Wait(d.life.Context()); err != nil {
		t.Fatalf("capture the login environment: %v", err)
	}
	connection := &pluginConnection{name: plugin}
	if err := d.plugins.register(connection); err != nil {
		t.Fatal(err)
	}
	var params pluginDriverRegisterParams
	if err := json.Unmarshal([]byte(driver), &params); err != nil {
		t.Fatal(err)
	}
	if err := d.plugins.registerDriver(connection, params); err != nil {
		t.Fatal(err)
	}
	return d.harnesses()
}

// MachineCommands gives the types of the call and of the answer of each command that runs on the machine it names.
func MachineCommands(t testing.TB) map[string][2]reflect.Type {
	t.Helper()
	types := map[string][2]reflect.Type{}
	for command, part := range (&Daemon{}).machineParts() {
		call, err := part.decode([]byte("{}"))
		if err != nil {
			t.Fatal(err)
		}
		types[command] = [2]reflect.Type{reflect.TypeOf(call), part.answers}
	}
	return types
}

// MachineMessages gives the types of what goes between machines and is no command, by what carries it.
func MachineMessages() map[string]reflect.Type {
	return map[string]reflect.Type{
		"app relay": reflect.TypeFor[appRelayCredentials](),
		"copy":      reflect.TypeFor[[]protocol.CopyRow](),
		"forward":   reflect.TypeFor[forwardRequest](),
		"recover":   reflect.TypeFor[outpostMachine](),
		"reverse":   reflect.TypeFor[reverseHeader](),
	}
}

const ModuleProgramLineMax = moduleProgramLineMax

func listenAgentSocketInMemory(string) (net.Listener, error) { return memnet.Listen(), nil }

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

func UseShippedPasteGap(t testing.TB) {
	sessionmonitor.SubmitDelay = shippedSessionInputSubmitDelay
	t.Cleanup(func() { sessionmonitor.SubmitDelay = 0 })
}

func ShortenInputPlacementWindow(t testing.TB) {
	shipped := sessionmonitor.InputPlacementWindow
	sessionmonitor.InputPlacementWindow = 200 * time.Millisecond
	t.Cleanup(func() { sessionmonitor.InputPlacementWindow = shipped })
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

func (h *CheckoutCoordHarness) AcquireExclusiveLease(ctx context.Context, path, mainRepo, branch, kind string) (func(), error) {
	var leaseKind checkoutLeaseKind
	settlingRestore := false
	switch kind {
	case "creating":
		leaseKind = checkoutLeaseCreating
	case "removing":
		leaseKind = checkoutLeaseRemoving
	case "restoring":
		leaseKind = checkoutLeaseRestoring
	case "discarding":
		leaseKind = checkoutLeaseDiscarding
	case "settling":
		leaseKind = checkoutLeaseSettling
	case "settling_restore":
		leaseKind = checkoutLeaseSettling
		settlingRestore = true
	default:
		return nil, fmt.Errorf("unknown checkout lease kind %q", kind)
	}
	lease, err := h.d.checkoutCoord.acquireExclusiveOpts(ctx, checkoutKey{
		path:     path,
		mainRepo: mainRepo,
		branch:   branch,
	}, leaseKind, settlingRestore)
	if err != nil {
		return nil, err
	}
	return lease.release, nil
}

func (h *CheckoutCoordHarness) AcquireSharedForDir(ctx context.Context, dir string) (func(), bool, error) {
	lease, err := h.d.checkoutCoord.acquireShared(ctx, h.d.sharedCheckoutKey(ctx, dir))
	var unfinished *unfinishedCheckoutError
	if err != nil {
		return nil, errors.As(err, &unfinished), err
	}
	return lease.release, false, nil
}

func (h *CheckoutCoordHarness) AcquireSharedForKey(ctx context.Context, path, mainRepo, branch string) (func(), bool, error) {
	lease, err := h.d.checkoutCoord.acquireShared(ctx, checkoutKey{
		path:     path,
		mainRepo: mainRepo,
		branch:   branch,
	})
	var unfinished *unfinishedCheckoutError
	if err != nil {
		return nil, errors.As(err, &unfinished), err
	}
	return lease.release, false, nil
}

func (h *CheckoutCoordHarness) SharedCheckoutKey(ctx context.Context, dir string) (path, mainRepo, branch string) {
	key := h.d.sharedCheckoutKey(ctx, dir)
	return key.path, key.mainRepo, key.branch
}

func (h *CheckoutCoordHarness) VerifyRunCheckoutMutationRequiresExclusiveLease(ctx context.Context, dir string) error {
	noop := func(context.Context, *git.Client) error { return nil }
	task := gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}
	repo := filepath.Join(filepath.Dir(dir), "repo")
	otherDir := filepath.Join(filepath.Dir(dir), "other-wt")
	target := checkoutKey{path: dir, mainRepo: repo, branch: "feat/target"}

	if err := h.d.runCheckoutMutation(ctx, nil, target, task, noop); !errors.Is(err, errCheckoutLeaseRequired) {
		return fmt.Errorf("nil lease: got %v, want errCheckoutLeaseRequired", err)
	}
	shared, err := h.d.checkoutCoord.acquireShared(ctx, target)
	if err != nil {
		return fmt.Errorf("acquireShared: %w", err)
	}
	defer shared.release()
	if err := h.d.runCheckoutMutation(ctx, shared, target, task, noop); !errors.Is(err, errCheckoutLeaseRequired) {
		return fmt.Errorf("shared lease: got %v, want errCheckoutLeaseRequired", err)
	}
	shared.release()

	exclusive, err := h.d.checkoutCoord.acquireExclusive(ctx, target, checkoutLeaseCreating)
	if err != nil {
		return fmt.Errorf("acquireExclusive: %w", err)
	}
	if err := h.d.runCheckoutMutation(ctx, exclusive, checkoutKey{}, task, noop); !errors.Is(err, errCheckoutLeaseRequired) {
		exclusive.release()
		return fmt.Errorf("empty target: got %v, want errCheckoutLeaseRequired", err)
	}
	if err := h.d.runCheckoutMutation(ctx, exclusive, checkoutKey{path: otherDir, mainRepo: repo, branch: "feat/target"}, task, noop); !errors.Is(err, errCheckoutLeaseRequired) {
		exclusive.release()
		return fmt.Errorf("mismatched path: got %v, want errCheckoutLeaseRequired", err)
	}
	if err := h.d.runCheckoutMutation(ctx, exclusive, checkoutKey{path: dir, mainRepo: repo, branch: "feat/other"}, task, noop); !errors.Is(err, errCheckoutLeaseRequired) {
		exclusive.release()
		return fmt.Errorf("mismatched branch: got %v, want errCheckoutLeaseRequired", err)
	}
	if err := h.d.runCheckoutMutation(ctx, exclusive, target, task, noop); err != nil {
		exclusive.release()
		return fmt.Errorf("active exclusive lease covering target: got %v, want nil", err)
	}
	exclusive.release()
	if err := h.d.runCheckoutMutation(ctx, exclusive, target, task, noop); !errors.Is(err, errCheckoutLeaseRequired) {
		return fmt.Errorf("released exclusive lease: got %v, want errCheckoutLeaseRequired", err)
	}

	pathOnly, err := h.d.checkoutCoord.acquireExclusive(ctx, checkoutKey{path: dir}, checkoutLeaseCreating)
	if err != nil {
		return fmt.Errorf("acquireExclusive path-only: %w", err)
	}
	defer pathOnly.release()
	if err := h.d.runCheckoutMutation(ctx, pathOnly, target, task, noop); !errors.Is(err, errCheckoutLeaseRequired) {
		return fmt.Errorf("path-only lease for branch target: got %v, want errCheckoutLeaseRequired", err)
	}
	return nil
}

func VerifyCheckoutKeyMergeSwapPreservesBothPaths(wtA, wtB, repo string) error {
	base := normalizeCheckoutKey(checkoutKey{path: wtA, mainRepo: repo, branch: "feat-a"})
	merged := base.merge(checkoutKey{path: wtB, mainRepo: repo, branch: "feat-b"})
	swapped := merged.merge(checkoutKey{path: wtA})
	if swapped.path != wtA || swapped.extraPath != wtB {
		return fmt.Errorf("swapped = %+v, want path=%s extraPath=%s", swapped, wtA, wtB)
	}
	for _, probe := range []string{wtA, wtB} {
		if _, ok := swapped.coversPath(probe); !ok {
			return fmt.Errorf("swapped key lost coverage of %s", probe)
		}
	}
	return nil
}

type SessionPhase = sessionPhase

const (
	SessionPhaseClosed      = sessionPhaseClosed
	SessionPhaseLaunching   = sessionPhaseLaunching
	SessionPhaseLive        = sessionPhaseLive
	SessionPhaseHidden      = sessionPhaseHidden
	SessionPhaseRecoverable = sessionPhaseRecoverable
	SessionPhaseClosing     = sessionPhaseClosing
)

func CanTransitionSessionPhase(from, to SessionPhase) bool {
	return canTransitionSessionPhase(from, to)
}

type SessionLivenessFacts = sessionLivenessFacts

func SessionRuntimeLive(f SessionLivenessFacts) bool {
	return sessionRuntimeLive(f)
}

type SessionFSMHarness struct {
	c sessionLifecycleCoordinator
}

func NewSessionFSMHarness() *SessionFSMHarness {
	return &SessionFSMHarness{}
}

func (h *SessionFSMHarness) Phase(id protocol.SessionID) (SessionPhase, bool) {
	return h.c.phaseOf(id)
}

func (h *SessionFSMHarness) EntryCount() int {
	h.c.mu.Lock()
	defer h.c.mu.Unlock()
	return len(h.c.entries)
}

func (h *SessionFSMHarness) SeedPhase(id protocol.SessionID, phase SessionPhase) {
	h.c.seedPhase(id, phase)
}

func (h *SessionFSMHarness) Transition(id protocol.SessionID, to SessionPhase) error {
	return h.c.transitionTo(id, to, false)
}

func (h *SessionFSMHarness) BeginLaunch(ctx context.Context, id protocol.SessionID) (context.Context, func(), error) {
	return h.c.beginLaunch(ctx, id)
}

func (h *SessionFSMHarness) TryResumeLaunch(ctx context.Context, id protocol.SessionID) (context.Context, func(), bool) {
	return h.c.tryResumeLaunch(ctx, id)
}

func (h *SessionFSMHarness) BeginAttachedRun(ctx context.Context, id protocol.SessionID) (context.Context, func(), error) {
	return h.c.beginAttachedRun(ctx, id)
}

func (h *SessionFSMHarness) MarkLive(id protocol.SessionID) error {
	return h.c.markLive(id)
}

func (h *SessionFSMHarness) MarkHidden(id protocol.SessionID) error {
	return h.c.markHidden(id)
}

func (h *SessionFSMHarness) MarkRecoverable(id protocol.SessionID) error {
	return h.c.markRecoverable(id)
}

func (h *SessionFSMHarness) BeginClosing(id protocol.SessionID) (<-chan struct{}, bool, func(), error) {
	return h.c.beginClosing(id)
}

func (h *SessionFSMHarness) MarkClosed(id protocol.SessionID) error {
	return h.c.markClosed(id)
}

func (h *SessionFSMHarness) AcquireTeardownLock(id protocol.SessionID) (func(), error) {
	lease, err := h.c.acquireTeardownLock(id)
	if err != nil {
		return nil, err
	}
	return lease.unlock, nil
}

func (h *SessionFSMHarness) AcquireClose(id protocol.SessionID, isLaunching func() bool, dropLaunch func()) (func(), bool) {
	lease, dropped := h.c.acquireClose(id, isLaunching, dropLaunch)
	if lease == nil {
		return nil, dropped
	}
	return lease.unlock, dropped
}

func (h *SessionFSMHarness) WaitForTeardown(id protocol.SessionID) {
	h.c.waitForTeardown(id)
}

func (h *SessionFSMHarness) ObserveRuntimePhase(id protocol.SessionID, observed SessionPhase) SessionPhase {
	return h.c.observeRuntimePhase(id, observed)
}

func (h *SessionFSMHarness) SyncMonitorLiveness(id protocol.SessionID, recoverable, hidden bool) {
	h.c.syncMonitorLiveness(id, recoverable, hidden)
}

func (h *CheckoutCoordHarness) CloseSession(id protocol.SessionID) error {
	_, err := h.d.store.CloseSession(id, store.SessionClose{By: who.User()}, time.Now())
	if err == nil {
		h.d.forgetMonitor(id)
		h.d.markSessionClosed(id)
	}
	return err
}

func (h *CheckoutCoordHarness) SessionRuntimeLive(id protocol.SessionID) bool {
	return h.d.store.SessionRuntimeRecords(id).Live
}

func (h *CheckoutCoordHarness) BeginSessionLaunch(ctx context.Context, id protocol.SessionID) (func(), error) {
	_, end, err := h.d.sessionLifecycles.beginLaunch(ctx, id)
	if err != nil {
		return nil, err
	}
	return func() {
		end()
		h.d.settleLaunchPhaseAfterRun(id)
	}, nil
}

func (h *CheckoutCoordHarness) ReopenSessionRuntime(id protocol.SessionID, dir, profileID string) (alreadyRunning bool, err error) {
	start, err := h.d.admitSessionDirectory(context.Background(), id, dir)
	if err != nil {
		return false, err
	}
	var outcome *sessionRuntimeReopened
	err = h.d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		outcome, err = h.d.reopenSessionRuntimeWithProtection(protection, sessionReopenPlan{
			SessionID: id,
			Start:     start,
			ProfileID: profileID,
		})
		return err
	})
	if outcome != nil {
		alreadyRunning = outcome.AlreadyRunning
	}
	return alreadyRunning, err
}

func (h *CheckoutCoordHarness) ReopenWithZeroAdmission(session protocol.SessionID) error {
	_, err := h.d.reopenSessionRuntime(sessionReopenPlan{SessionID: session})
	return err
}

func (h *CheckoutCoordHarness) ReopenWithAnotherSessionsAdmission(session, other protocol.SessionID) error {
	admission, err := h.d.admitSessionDirectory(context.Background(), other, "")
	if err != nil {
		return fmt.Errorf("admit the other session's directory: %w", err)
	}
	_, err = h.d.reopenSessionRuntime(sessionReopenPlan{SessionID: session, Start: admission})
	return err
}

func (h *CheckoutCoordHarness) SessionClosed(id protocol.SessionID) bool {
	entry := h.d.store.SessionLedgerEntry(id)
	return entry != nil && protocol.Deref(entry.ClosedAt) != ""
}

func (h *CheckoutCoordHarness) AddWorktreeRow(mainRepo, path, branch string) {
	h.d.store.AddWorktree(&store.Worktree{MainRepo: mainRepo, Path: path, Branch: branch})
}

func (h *CheckoutCoordHarness) BeginSavingRow(row store.SavedCheckout) error {
	return h.d.store.BeginSavingCheckout(row, time.Now())
}

func (h *CheckoutCoordHarness) EnsureGardenCollections() {
	h.d.ensureGardenCollections()
}

func (h *CheckoutCoordHarness) SavedCheckoutExists(mainRepo, path, generation string) bool {
	rows, err := h.d.store.SavedCheckoutsFor(mainRepo, path, "")
	if err != nil {
		return false
	}
	for _, r := range rows {
		if r.Generation == generation {
			return true
		}
	}
	return false
}

func (h *CheckoutCoordHarness) SetSessionServerLifetime(id protocol.SessionID) error {
	return h.d.store.SetSessionLifetime(id, harness.InServer)
}

func (h *CheckoutCoordHarness) SetResumeSessionID(id protocol.SessionID, conversation string) {
	h.d.store.SetResumeSessionID(id, conversation)
}

func (h *CheckoutCoordHarness) ServerOwns(id protocol.SessionID) bool {
	return h.d.serverOwns(id)
}

func (h *CheckoutCoordHarness) VerifyCloseCanceledResumedLaunchSkipsStepFailure(s *protocol.Session) error {
	if err := h.AddStoredLaunch(s); err != nil {
		return err
	}
	launchCtx, end, ok := h.d.tryResumeSessionLaunch(h.d.life.Context(), s.ID)
	if !ok {
		return fmt.Errorf("tryResumeSessionLaunch(%s) returned false", s.ID)
	}
	canceled := make(chan struct{})
	go func() {
		defer close(canceled)
		h.d.sessionLifecycles.cancelAndWaitLaunch(s.ID)
	}()
	<-launchCtx.Done()

	msg := &protocol.SpawnSessionMessage{
		Cmd:       protocol.CmdSpawnSession,
		ID:        s.ID,
		ProfileID: s.ProfileID,
		Agent:     string(s.Agent),
		Kind:      protocol.Ptr(s.Kind),
		Cwd:       s.Directory,
	}
	policy := internalSpawnPolicy{
		resumesLaunch: true,
		userStarted:   true,
		launchCtx:     launchCtx,
		endLaunch:     end,
	}
	_ = h.d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
		lease := h.d.lockSessionLifecycle(s.ID)
		defer lease.unlock()
		req := &spawnRequest{msg: msg, policy: policy}
		_, _ = h.d.runSpawnRequestLocked(context.Background(), protection, req)
		return nil
	})
	<-canceled

	stored, exists := h.d.store.SessionLaunch(s.ID)
	if !exists {
		return fmt.Errorf("stored launch for %s was dropped unexpectedly", s.ID)
	}
	for _, step := range stored.Steps {
		if step.State == protocol.LaunchStepStateFailed {
			return fmt.Errorf("close-canceled resumed launch marked step failed: %+v", step)
		}
	}
	return nil
}

func (h *CheckoutCoordHarness) SessionState(id protocol.SessionID) protocol.SessionState {
	if s := h.d.store.Get(id); s != nil {
		return s.State
	}
	return ""
}

func (h *CheckoutCoordHarness) AddSessionWithRuntime(s *protocol.Session, withIntent, runtimeLive bool) error {
	h.d.store.Add(s, s.Label)
	if withIntent {
		if err := h.d.store.SetLaunchIntent(s.ID, store.LaunchIntent{Executable: string(s.Agent)}); err != nil {
			return err
		}
	}
	now := time.Now()
	if !h.d.store.SaveSessionRuntime(s.ID, store.SessionRuntimeState{
		Live:    runtimeLive,
		State:   s.State,
		Since:   now,
		Updated: now,
	}) {
		return fmt.Errorf("save runtime for %s", s.ID)
	}
	return nil
}

func (h *CheckoutCoordHarness) AddStoredLaunch(s *protocol.Session) error {
	return h.d.store.AddWithLaunchUnlessTeardown(s, s.Label, store.SessionLaunch{
		Request: []byte(`{}`),
		Steps:   []protocol.LaunchStep{{Kind: protocol.LaunchStepKindTerminal, Label: "Start", State: protocol.LaunchStepStateRunning}},
	})
}

func (h *CheckoutCoordHarness) ApplyRemoteView(id protocol.SessionID, state protocol.SessionState, live bool, rev uint64) {
	now := time.Now()
	view := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "outpost-test"},
		Revision: sessionmonitor.Value[uint64]{V: rev},
		Live:     sessionmonitor.Value[bool]{V: live},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: state, Since: now, Updated: now, Sequence: rev}},
	}
	h.d.applyHomeView(id, view, "", nil)
}

func (h *CheckoutCoordHarness) SessionPhase(ctx context.Context, id protocol.SessionID) SessionPhase {
	return h.d.sessionPhase(ctx, id)
}

func (h *CheckoutCoordHarness) SessionLive(ctx context.Context, id protocol.SessionID) bool {
	return h.d.sessionLive(ctx, id)
}

func (h *CheckoutCoordHarness) ClaimHolds(id protocol.SessionID) (bool, error) {
	p, err := h.d.readParties()
	if err != nil {
		return false, err
	}
	return p.holds(who.Session(id)), nil
}

func (h *CheckoutCoordHarness) PrepareSessionTeardown(id protocol.SessionID) (func(), error) {
	td, err := h.d.prepareSessionTeardown(id)
	if err != nil {
		return nil, err
	}
	return func() { h.d.cancelSessionTeardown(id, td) }, nil
}

func (h *CheckoutCoordHarness) BeginSessionClosing(id protocol.SessionID) (func(), error) {
	_, _, finish, err := h.d.sessionLifecycles.beginClosing(id)
	return finish, err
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
	d.clock = stepclock.New()
	if err := d.startEventBus(); err != nil {
		t.Fatalf("startEventBus: %v", err)
	}
	t.Cleanup(d.stopEventBus)
	stopJobQueue := make(chan struct{})
	jobQueueDone := make(chan struct{})
	t.Cleanup(func() {
		d.life.end()
		d.life.active.Wait()
		close(stopJobQueue)
		<-jobQueueDone
	})
	d.initBrout()
	setEnrollment := func(status enrollment.Status) {
		d.outpost.mu.Lock()
		d.installEnrollmentLocked(status)
		d.outpost.mu.Unlock()
	}
	setEnrollment(enrollment.Status{Role: enrollment.RoleHome})
	d.home.Start(d)
	go func() {
		defer close(jobQueueDone)
		for {
			select {
			case <-stopJobQueue:
				return
			case settled := <-d.jobQueueRoleChanged:
				if settled != nil {
					close(settled)
				}
			}
		}
	}()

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

	d.home.Hold(d, "move-nb-hold")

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

	receipt, err := d.deliverInbox(context.Background(), who.ToSession("s1"))
	if err != nil {
		t.Fatalf("deliverInbox while held returned error: %v", err)
	}
	if !strings.Contains(receipt.Detail, homeHeldReason) {
		t.Fatalf("deliverInbox while held detail = %q, want %q", receipt.Detail, homeHeldReason)
	}
	wake := d.lockMailboxWake(context.Background(), who.ToSession("s1"))
	mailboxReceipt, mailboxErr := d.deliverMailboxLocked(context.Background(), who.ToSession("s1"), wake)
	wake.gate.unlock()
	if mailboxErr != nil || mailboxReceipt.Detail != "" {
		t.Fatalf("deliverMailboxLocked while held = (%+v, %v), want zero receipt and nil error", mailboxReceipt, mailboxErr)
	}
	if _, err := d.ringSession(context.Background(), "s1", true); err != nil {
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

	d.home.Resume(d)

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
	d.life.active.Wait()
}

func startedHome(t testing.TB, dir string) (*Daemon, func(enrollment.Status)) {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, "home.db"))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })

	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)
	d.clock = stepclock.New()
	if err := d.startEventBus(); err != nil {
		t.Fatalf("startEventBus: %v", err)
	}
	t.Cleanup(d.stopEventBus)
	stopJobQueue := make(chan struct{})
	jobQueueDone := make(chan struct{})
	t.Cleanup(func() {
		d.life.end()
		d.life.active.Wait()
		close(stopJobQueue)
		<-jobQueueDone
	})
	d.initBrout()
	setEnrollment := func(status enrollment.Status) {
		d.outpost.mu.Lock()
		d.installEnrollmentLocked(status)
		d.outpost.mu.Unlock()
	}
	setEnrollment(enrollment.Status{Role: enrollment.RoleHome})
	d.home.Start(d)
	go func() {
		defer close(jobQueueDone)
		for {
			select {
			case <-stopJobQueue:
				return
			case settled := <-d.jobQueueRoleChanged:
				if settled != nil {
					close(settled)
				}
			}
		}
	}()
	return d, setEnrollment
}

func VerifyAGitHubClientOutlivesAHeldHome(t testing.TB, dir, host string) {
	t.Helper()
	d, _ := startedHome(t, dir)
	homeCtx, _ := d.home.Context()
	if err := d.discoverGitHubHostsContext(homeCtx, true); err != nil {
		t.Fatalf("find the GitHub hosts: %v", err)
	}
	d.home.Hold(d, "move-pacing")
	d.home.Resume(d)
	d.life.active.Wait()

	client, ok := d.ghRegistry.Get(host)
	if !ok {
		t.Fatalf("no client of %s", host)
	}
	const pastTheBurst = 61
	for asked := range pastTheBurst {
		if _, err := client.SearchAuthoredPRs(); err != nil {
			t.Fatalf("request %d to %s after a rolled back home move: %v", asked+1, host, err)
		}
	}
}

func VerifyHomeContextLifecycleAndRoleTransitions(t testing.TB, dir string) {
	t.Helper()
	d, setEnrollment := startedHome(t, dir)
	st := d.store

	ctx1, ok := d.home.Context()
	if !ok || ctx1.Err() != nil {
		t.Fatalf("active Home.Context() = (ok=%v, err=%v), want (true, nil)", ok, ctx1.Err())
	}
	derived1, cancelDerived1, ok := d.home.DeriveContext(context.Background())
	if !ok || derived1.Err() != nil {
		t.Fatalf("active Home.DeriveContext() = (ok=%v, err=%v), want (true, nil)", ok, derived1.Err())
	}
	defer cancelDerived1()

	workerDone := make(chan struct{})
	if !d.home.Spawn(d, "testHomeWorker", func(ctx context.Context) {
		<-ctx.Done()
		close(workerDone)
	}) {
		t.Fatal("Home.Go returned false while active")
	}

	d.home.Hold(d, "move-ctx")

	select {
	case <-workerDone:
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("Home.Hold did not terminate Home.Go worker via Home.Context()")
	}
	select {
	case <-derived1.Done():
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("Home.Hold did not cancel Home.DeriveContext()")
	}
	if ctx, ok := d.home.Context(); ok || ctx.Err() == nil {
		t.Fatalf("held Home.Context() = (ok=%v, err=%v), want (false, canceled)", ok, ctx.Err())
	}
	if d.home.Spawn(d, "testHomeWorkerWhileHeld", func(context.Context) {}) {
		t.Fatal("Home.Go spawned work while Home was held")
	}
	if d.life.Context().Err() != nil {
		t.Fatalf("Daemon machine context canceled on Home.Hold: %v", d.life.Context().Err())
	}
	if !d.store.Home().Fenced() {
		t.Fatal("Home.Hold did not fence HomeStore")
	}
	if err := d.store.Machine().SaveAdapterTerminal("machine-term-during-hold", "codex"); err != nil {
		t.Fatalf("MachineStore write failed while Home was held: %v", err)
	}
	d.performDatabaseBackup()
	d.home.lastBackupMu.Lock()
	backupAtHeld := d.home.lastBackupAt
	d.home.lastBackupMu.Unlock()
	if !backupAtHeld.IsZero() {
		t.Fatalf("performDatabaseBackup ran while Home was held: lastBackupAt=%v", backupAtHeld)
	}

	d.home.Resume(d)
	d.life.active.Wait()
	ctx2, ok := d.home.Context()
	if !ok || ctx2.Err() != nil {
		t.Fatalf("resumed Home.Context() = (ok=%v, err=%v), want (true, nil)", ok, ctx2.Err())
	}
	if ctx2 == ctx1 {
		t.Fatal("Home.Resume reused canceled Home.Context()")
	}
	if d.store.Home().Fenced() {
		t.Fatal("Home.Resume left HomeStore fenced")
	}

	d.home.StartYielded()
	select {
	case <-ctx2.Done():
	default:
		t.Fatal("Home.StartYielded did not cancel active Home.Context()")
	}
	if !d.home.Yielded() || d.home.IdleReason() != homeYieldedReason {
		t.Fatalf("Home yielded state = (yielded=%v, reason=%q)", d.home.Yielded(), d.home.IdleReason())
	}
	d.home.Resume(d)
	d.life.active.Wait()
	ctx3, ok := d.home.Context()
	if !ok || ctx3.Err() != nil {
		t.Fatalf("Home.Context() after resume from yield = (ok=%v, err=%v), want (true, nil)", ok, ctx3.Err())
	}

	d.home.dispatchSeedsMu.Lock()
	d.home.dispatchSeedsLoaded = true
	d.home.dispatchSeeds = map[protocol.SessionID]string{"s1": "seed-1"}
	d.home.dispatchSeedsMu.Unlock()
	d.home.launchFetch.mu.Lock()
	d.home.launchFetch.finishedAt = time.Now()
	d.home.launchFetch.mu.Unlock()
	d.home.attention.mu.Lock()
	d.home.attention.stops = map[protocol.SessionID]stepclock.Timer{
		"s1": d.clock.AfterFunc(AttentionStopTimer, time.Hour, func() {}),
	}
	finishedFired := make(chan struct{}, 1)
	d.home.attention.finished = map[protocol.SessionID]*finishedAgent{
		"s1": {
			verdict:  attention.LogEntry{Session: "s1", Reason: "done"},
			deadline: d.clock.AfterFunc(AttentionFinishedTimer, time.Hour, func() { finishedFired <- struct{}{} }),
		},
	}
	d.home.attention.judged = map[protocol.SessionID]judgedFacts{
		"s1": {key: "k1", subjects: []string{"s1"}},
	}
	d.home.attention.surfaced = map[protocol.SessionID]surfacedTurn{
		"s1": {},
	}
	d.home.attention.mu.Unlock()
	d.scheduleEmptyDesktopRemoval(time.Now().Add(time.Hour))
	st.SetSetting(setting.AttentionSupervisor.Key, "true")

	profs, err := st.ListProfiles(false)
	if err != nil || len(profs) == 0 {
		t.Fatalf("ListProfiles: %v (len=%d)", err, len(profs))
	}
	def, err := st.UpsertAutomationDefinition(0, "auto-hold-check", `{"version":1}`, profs[0].ID, time.Now())
	if err != nil {
		t.Fatalf("UpsertAutomationDefinition: %v", err)
	}
	autoRun, _, err := st.ClaimManualAutomationRun(def.ID, "req-hold-1", "subj-1", `{}`, def.Revision, `{}`, time.Now(), store.AutomationRunReservation{})
	if err != nil {
		t.Fatalf("ClaimManualAutomationRun: %v", err)
	}

	demoteWorkerDone := make(chan struct{})
	if !d.home.Spawn(d, "testHomeWorkerDemote", func(ctx context.Context) {
		<-ctx.Done()
		close(demoteWorkerDone)
	}) {
		t.Fatal("Home.Go returned false before demotion")
	}

	setEnrollment(enrollment.Status{Role: enrollment.RoleOutpost, HomeID: "remote-home"})
	d.home.ApplyEnrollment(d, homeReconcile{configureBrout: true, configureNotebookSync: true})

	select {
	case <-demoteWorkerDone:
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("ApplyEnrollment demotion did not cancel Home.Context() worker")
	}
	if d.home.Active() {
		t.Fatal("Home.Active() = true after demotion to outpost")
	}
	if got := d.home.Refusal("outpost-only"); got != "outpost-only" {
		t.Fatalf("Home.Refusal after demotion = %q, want outpost-only", got)
	}
	d.home.dispatchSeedsMu.Lock()
	seedsLoaded := d.home.dispatchSeedsLoaded
	d.home.dispatchSeedsMu.Unlock()
	if seedsLoaded {
		t.Fatal("ApplyEnrollment demotion did not reset dispatchSeedsLoaded")
	}
	d.home.launchFetch.mu.Lock()
	launchFinished := d.home.launchFetch.finishedAt
	d.home.launchFetch.mu.Unlock()
	if !launchFinished.IsZero() {
		t.Fatal("ApplyEnrollment demotion did not reset launchFetch.finishedAt")
	}
	d.home.attention.mu.Lock()
	stopsLeft := len(d.home.attention.stops)
	finishedLeft := len(d.home.attention.finished)
	judgedLeft := len(d.home.attention.judged)
	surfacedLeft := len(d.home.attention.surfaced)
	d.home.attention.mu.Unlock()
	if stopsLeft != 0 || finishedLeft != 0 || judgedLeft != 0 || surfacedLeft != 0 {
		t.Fatalf("ApplyEnrollment demotion left attention state: stops=%d finished=%d judged=%d surfaced=%d", stopsLeft, finishedLeft, judgedLeft, surfacedLeft)
	}
	d.clock.Advance(2 * time.Hour)
	select {
	case <-finishedFired:
		t.Fatal("AttentionFinishedTimer fired after demotion pauseAttentionCheckpoints")
	default:
	}
	d.armAttentionElapsed("s1", protocol.SessionAgent("claude"), sessionmonitor.View{
		State:           sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: d.clock.Now()}},
		BackgroundTasks: sessionmonitor.Value[[]sessionmonitor.BackgroundTask]{V: []sessionmonitor.BackgroundTask{{}}},
	})
	d.home.attention.mu.Lock()
	elapsedLeft := len(d.home.attention.elapsed)
	d.home.attention.mu.Unlock()
	if elapsedLeft != 0 {
		t.Fatalf("armAttentionElapsed armed %d timers while demoted", elapsedLeft)
	}
	d.markFinished(attention.LogEntry{Session: "s1", Reason: "should-not-write"})
	d.attentionFactChanged(bus.Event{Name: FactSessionClosed, Subject: "s1"})
	if _, err := os.Stat(d.attentionLogPath()); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("attention log written while demoted: stat err=%v", err)
	}
	if nbRun, nbErr := d.startNotebookSync(d.daemonInstanceID, true, []string{"peer-1"}, nil, nil); nbRun != nil || nbErr != nil {
		t.Fatalf("startNotebookSync while inactive Home = (%+v, %v), want (nil, nil)", nbRun, nbErr)
	}
	if _, err := os.Stat(filepath.Join(d.notebookSyncDir(), "index")); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("startNotebookSync opened attnsync index while inactive Home: stat err=%v", err)
	}
	if _, err := d.handleAutomationDeliveryError(autoRun, context.Canceled); !errors.Is(err, context.Canceled) {
		t.Fatalf("handleAutomationDeliveryError while inactive Home err = %v, want context.Canceled", err)
	}
	reloadedAuto, err := st.GetAutomationRun(autoRun.ID)
	if err != nil {
		t.Fatalf("GetAutomationRun after inactive-home cancel: %v", err)
	}
	if reloadedAuto.State != store.AutomationRunStatePending {
		t.Fatalf("automation run state after inactive-home cancel = %q, want %q", reloadedAuto.State, store.AutomationRunStatePending)
	}
	d.home.emptyDesktops.mu.Lock()
	emptyTimer := d.home.emptyDesktops.timer
	d.home.emptyDesktops.mu.Unlock()
	if emptyTimer != nil {
		t.Fatal("ApplyEnrollment demotion left emptyDesktops timer armed")
	}

	d.performDatabaseBackup()
	d.doPRPoll()
	if inactiveCtx, _ := d.home.Context(); inactiveCtx != nil {
		d.startAttentionCheckpoints(inactiveCtx)
	}
	if _, err := d.deliverInbox(context.Background(), who.ToSession("s1")); err != nil {
		t.Fatalf("deliverInbox in outpost mode returned error: %v", err)
	}
	if err := d.store.Machine().SaveAdapterTerminal("machine-term-outpost", "claude"); err != nil {
		t.Fatalf("MachineStore write failed in outpost mode: %v", err)
	}
	if err := d.store.Mirror().ApplyCopy(context.Background(), "remote-home", []protocol.CopyRow{
		{
			Table: protocol.CopyTableSettings,
			Key:   "theme",
			Seq:   1,
			Columns: protocol.RecordUnknown{
				"key":   "theme",
				"value": "light",
			},
		},
	}); err != nil {
		t.Fatalf("MirrorStore.ApplyCopy failed in outpost mode: %v", err)
	}
	if got := d.store.Mirror().CopiedSetting("theme", "remote-home"); got != "light" {
		t.Fatalf("MirrorStore copied setting = %q, want light", got)
	}

	setEnrollment(enrollment.Status{Role: enrollment.RoleHome})
	d.home.ApplyEnrollment(d, homeReconcile{configureBrout: true, configureNotebookSync: true})
	d.life.active.Wait()
	ctx4, ok := d.home.Context()
	if !ok || ctx4.Err() != nil {
		t.Fatalf("re-promoted Home.Context() = (ok=%v, err=%v), want (true, nil)", ok, ctx4.Err())
	}
	if !d.home.WaitActive(context.Background()) {
		t.Fatal("Home.WaitActive returned false after re-promotion to Home")
	}
	staleCtx, cancelStale := context.WithCancel(context.Background())
	cancelStale()
	if !d.recoverAutomationsAtStart(staleCtx) {
		t.Fatal("recoverAutomationsAtStart(canceledHomeCtx) returned false while daemon not stopping")
	}

	outpostDir := filepath.Join(dir, "outpost-promote")
	if err := os.MkdirAll(outpostDir, 0o700); err != nil {
		t.Fatalf("mkdir outpost-promote: %v", err)
	}
	outpostStore, err := store.NewWithDB(filepath.Join(outpostDir, store.HomeDBFileName))
	if err != nil {
		t.Fatalf("store.NewWithDB(outpost-promote): %v", err)
	}
	t.Cleanup(func() { _ = outpostStore.Close() })
	outpostDaemon := newForTestingOn(t, filepath.Join(outpostDir, "attn.sock"), outpostStore)
	if err := outpostDaemon.startEventBus(); err != nil {
		t.Fatalf("outpostDaemon.startEventBus: %v", err)
	}
	t.Cleanup(outpostDaemon.stopEventBus)
	outpostDaemon.initBrout()
	outpostDaemon.outpost.mu.Lock()
	outpostDaemon.installEnrollmentLocked(enrollment.Status{Role: enrollment.RoleOutpost, HomeID: "remote-home"})
	outpostDaemon.outpost.mu.Unlock()
	outpostDaemon.home.Start(outpostDaemon)
	if outpostDaemon.home.Active() {
		t.Fatal("outpost-booted daemon started with Home.Active() = true")
	}
	if cols, err := outpostStore.ListDocumentCollections(); err != nil || len(cols) != 0 {
		t.Fatalf("outpost-booted daemon collections before promotion = (%d, %v), want 0", len(cols), err)
	}

	outpostDaemon.outpost.mu.Lock()
	outpostDaemon.installEnrollmentLocked(enrollment.Status{Role: enrollment.RoleHome})
	outpostDaemon.outpost.mu.Unlock()
	outpostDaemon.home.ApplyEnrollment(outpostDaemon, homeReconcile{configureBrout: true, configureNotebookSync: true})
	outpostDaemon.life.active.Wait()

	cols, err := outpostStore.ListDocumentCollections()
	if err != nil {
		t.Fatalf("ListDocumentCollections after promotion: %v", err)
	}
	hasGarden, hasCrew := false, false
	for _, col := range cols {
		if col.Namespace == garden.Namespace && col.Collection == garden.CollectionSeeds {
			hasGarden = true
		}
		if col.Namespace == crew.Namespace && col.Collection == crew.CollectionMembers {
			hasCrew = true
		}
	}
	if !hasGarden || !hasCrew {
		t.Fatalf("ApplyEnrollment Outpost -> Home promotion did not declare collections: garden=%v crew=%v", hasGarden, hasCrew)
	}
	outpostDaemon.home.attention.mu.Lock()
	attentionStarted := !outpostDaemon.home.attention.startedAt.IsZero()
	outpostDaemon.home.attention.mu.Unlock()
	if !attentionStarted {
		t.Fatal("ApplyEnrollment Outpost -> Home promotion did not start attention checkpoints")
	}
}

func VerifyMonitorRuntimeFactsAndLegacyDecode(t testing.TB, dir string) {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, "facts.db"))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)

	id := protocol.SessionID("snap-session")
	st.Add(&protocol.Session{
		ID:        id,
		Label:     "",
		Directory: dir,
		Agent:     "claude",
		State:     protocol.SessionStateWorking,
		Kind:      protocol.SessionKindTerminal,
	}, "")

	t0 := time.Date(2026, 12, 21, 10, 0, 0, 0, time.UTC)
	t1 := t0.Add(30 * time.Second)
	t2 := t1.Add(10 * time.Second)

	prev := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "ep-1"},
		Revision: sessionmonitor.Value[uint64]{V: 1},
		Live:     sessionmonitor.Value[bool]{V: false},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: t0, Updated: t0, Sequence: 1}},
		Turn:     sessionmonitor.Value[sessionmonitor.TurnStamps]{V: sessionmonitor.TurnStamps{OpenedAt: t0}},
	}
	next := sessionmonitor.View{
		Epoch:              sessionmonitor.Value[string]{V: "ep-1"},
		Revision:           sessionmonitor.Value[uint64]{V: 2},
		Live:               sessionmonitor.Value[bool]{V: true},
		State:              sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateWaitingInput, Since: t1, Updated: t1, Sequence: 2, Reason: "run_failed", Broadcast: true}},
		AutoSettle:         sessionmonitor.Value[sessionmonitor.AutoSettleView]{V: sessionmonitor.AutoSettleView{FiresAt: t2, DismissArmed: true}},
		UserRun:            sessionmonitor.Value[bool]{V: true},
		LastUserRunAt:      sessionmonitor.Value[time.Time]{V: t0},
		UserStop:           sessionmonitor.Value[bool]{V: true},
		NotificationStop:   sessionmonitor.Value[bool]{V: false},
		Turn:               sessionmonitor.Value[sessionmonitor.TurnStamps]{V: sessionmonitor.TurnStamps{OpenedAt: t0, SettledAt: t1, SettledBy: sessionmonitor.SettledByUser}},
		HarnessTitle:       sessionmonitor.Value[string]{V: "Fix bug"},
		Branch:             sessionmonitor.Value[git.BranchInfo]{V: git.BranchInfo{Branch: "feat/snap", IsWorktree: true, MainRepo: "/repo"}},
		LastModelRequestAt: sessionmonitor.Value[time.Time]{V: t1},
		RunRecord:          sessionmonitor.Value[sessionmonitor.RunRecord]{V: sessionmonitor.RunRecord{ID: "run-9", Path: "/tmp/transcript.jsonl"}},
	}

	facts := d.monitorRuntimeFacts(id, prev, next)
	wantNames := map[string]bool{
		FactSessionLiveChanged:   false,
		FactSessionRenamed:       false,
		FactSessionBranchChanged: false,
		FactSessionStateChanged:  false,
	}
	for _, fact := range facts {
		if _, ok := wantNames[fact.Name]; ok {
			wantNames[fact.Name] = true
		}
		var raw map[string]json.RawMessage
		if err := json.Unmarshal([]byte(fact.Payload), &raw); err != nil {
			t.Fatalf("fact %s payload is not valid JSON: %v", fact.Name, err)
		}
		if _, hasSnapKey := raw["snapshot"]; !hasSnapKey {
			t.Fatalf("fact %s payload missing snapshot key: %s", fact.Name, fact.Payload)
		}
		if fact.Name == FactSessionStateChanged {
			if got := string(raw["settled_by"]); got != `"user"` {
				t.Fatalf("state changed settled_by raw = %s, want %q", got, `"user"`)
			}
		}
		decoded, ok := decodeSessionRuntimeFact(bus.Event{Name: fact.Name, Subject: fact.Subject, Payload: json.RawMessage(fact.Payload)})
		if !ok || decoded.Snapshot == nil {
			t.Fatalf("decodeSessionRuntimeFact(%s) = (%+v, %t), want snapshot", fact.Name, decoded, ok)
		}
		view := decoded.Snapshot.toView()
		if view.Epoch.V != "ep-1" || view.Revision.V != 2 || !view.Live.V || view.State.V.State != protocol.SessionStateWaitingInput || view.State.V.Reason != "run_failed" {
			t.Fatalf("round-tripped view mismatch: %+v", view)
		}
		if view.HarnessTitle.V != "Fix bug" || view.Branch.V.Branch != "feat/snap" || !view.Branch.V.IsWorktree || view.RunRecord.V.ID != "run-9" || view.RunRecord.V.Path != "/tmp/transcript.jsonl" {
			t.Fatalf("round-tripped metadata mismatch: %+v", view)
		}
		if !view.AutoSettle.V.DismissArmed || !view.AutoSettle.V.FiresAt.Equal(t2) || !view.UserRun.V || !view.UserStop.V || view.Turn.V.SettledBy != sessionmonitor.SettledByUser {
			t.Fatalf("round-tripped turn/autosettle mismatch: %+v", view)
		}
	}
	for name, seen := range wantNames {
		if !seen {
			t.Fatalf("monitorRuntimeFacts omitted %s", name)
		}
	}

	modelReqPrev := next
	modelReqNext := next
	modelReqNext.LastModelRequestAt.V = t2
	modelReqNext.Turn.V = sessionmonitor.TurnStamps{OpenedAt: t2}
	modelReqFacts := d.monitorRuntimeFacts(id, modelReqPrev, modelReqNext)
	foundModelReq := false
	for _, fact := range modelReqFacts {
		if fact.Name == FactSessionModelRequestStarted {
			foundModelReq = true
			decoded, ok := decodeSessionRuntimeFact(bus.Event{Name: fact.Name, Subject: fact.Subject, Payload: json.RawMessage(fact.Payload)})
			if !ok || !decoded.Snapshot.LastModelRequestAt.Equal(t2) {
				t.Fatalf("model_request.started snapshot = (%+v, %t), want last_model_request_at=%s", decoded, ok, t2)
			}
		}
	}
	if !foundModelReq {
		t.Fatal("monitorRuntimeFacts omitted session.model_request.started")
	}

	legacySettled, hasSnap := decodeSessionRuntimeFact(bus.Event{Name: FactSessionStateChanged, Subject: string(id), Payload: json.RawMessage(`{"settled_by":"agent"}`)})
	if hasSnap || legacySettled.SettledBy != sessionmonitor.SettledByAgent {
		t.Fatalf("legacy settled_by decode = (%+v, %t), want hasSnap=false settled_by=agent", legacySettled, hasSnap)
	}
	legacyEmpty, hasSnap := decodeSessionRuntimeFact(bus.Event{Name: FactSessionStateChanged, Subject: string(id)})
	if hasSnap || legacyEmpty.SettledBy != "" || legacyEmpty.Snapshot != nil {
		t.Fatalf("legacy empty decode = (%+v, %t), want zero/false", legacyEmpty, hasSnap)
	}
}

func VerifyConsumersEvaluateCarriedSnapshotAfterLiveMutation(t testing.TB, dir string) {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, "consumers.db"))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)
	now := d.clock.Now()

	id := protocol.SessionID("push-snap-session")
	st.Add(&protocol.Session{
		ID:        id,
		Label:     "push-snap",
		Directory: dir,
		Agent:     "claude",
		State:     protocol.SessionStateIdle,
		Kind:      protocol.SessionKindTerminal,
	}, "")

	waitingAt := now.Add(-5 * time.Second)
	waitingView := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "ep-1"},
		Revision: sessionmonitor.Value[uint64]{V: 3},
		Live:     sessionmonitor.Value[bool]{V: true},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateWaitingInput, Since: waitingAt, Updated: waitingAt, Sequence: 3, Reason: string(sessionstate.ReasonStopFailed)}},
		Turn:     sessionmonitor.Value[sessionmonitor.TurnStamps]{V: sessionmonitor.TurnStamps{OpenedAt: waitingAt}},
		UserStop: sessionmonitor.Value[bool]{V: true},
	}
	evFact := sessionRuntimeFact(FactSessionStateChanged, id, waitingView, "")
	ev := bus.Event{Name: evFact.Name, Subject: evFact.Subject, Payload: json.RawMessage(evFact.Payload)}

	mutatedLiveView := waitingView
	mutatedLiveView.Revision.V = 4
	mutatedLiveView.State.V = sessionmonitor.StateView{State: protocol.SessionStateIdle, Since: now, Updated: now, Sequence: 4}
	mutatedLiveView.NotificationStop.V = true
	d.monitors().setSnapshot(id, mutatedLiveView)

	pushes := newPhonePushes(d, nil)
	note, ok := d.waitingNote(context.Background(), pushes, ev)
	if !ok || note.Kind != phonePushRunFailed {
		t.Fatalf("waitingNote with carried snapshot after live state mutated to idle = (%+v, %t), want kind=%q", note, ok, phonePushRunFailed)
	}

	approvalView := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "ep-1"},
		Revision: sessionmonitor.Value[uint64]{V: 6},
		Live:     sessionmonitor.Value[bool]{V: true},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStatePendingApproval, Since: waitingAt, Updated: waitingAt, Sequence: 6}},
		Turn:     sessionmonitor.Value[sessionmonitor.TurnStamps]{V: sessionmonitor.TurnStamps{OpenedAt: waitingAt}},
	}
	approvalFact := sessionRuntimeFact(FactSessionStateChanged, id, approvalView, "")
	approvalEv := bus.Event{Name: approvalFact.Name, Subject: approvalFact.Subject, Payload: json.RawMessage(approvalFact.Payload)}
	workingAfterApproval := approvalView
	workingAfterApproval.Revision.V = 7
	workingAfterApproval.State.V = sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: now, Updated: now, Sequence: 7}
	d.monitors().setSnapshot(id, workingAfterApproval)
	if staleApproval, ok := d.waitingNote(context.Background(), pushes, approvalEv); ok {
		t.Fatalf("waitingNote for PendingApproval after live state returned to working = %+v, want suppressed", staleApproval)
	}

	settledLiveView := mutatedLiveView
	settledLiveView.Revision.V = 5
	settledLiveView.Turn.V = sessionmonitor.TurnStamps{OpenedAt: waitingAt, SettledAt: now, SettledBy: sessionmonitor.SettledByUser}
	d.monitors().setSnapshot(id, settledLiveView)
	if staleNote, ok := d.waitingNote(context.Background(), pushes, ev); ok {
		t.Fatalf("waitingNote after user settled live turn = %+v, want suppressed", staleNote)
	}

	d.monitors().setSnapshot(id, waitingView)
	legacyEv := bus.Event{Name: FactSessionStateChanged, Subject: string(id)}
	if legacyNote, ok := d.waitingNote(context.Background(), pushes, legacyEv); !ok || legacyNote.Kind != phonePushRunFailed {
		t.Fatalf("waitingNote for legacy pre-snapshot event = (%+v, %t), want fallback to canonical view with kind=%q", legacyNote, ok, phonePushRunFailed)
	}

	st.Remove(id)
	if deletedNote, ok := d.waitingNote(context.Background(), pushes, ev); ok {
		t.Fatalf("waitingNote for deleted session = %+v, want suppressed", deletedNote)
	}

	profile, _, err := st.CreateProfile("Work")
	if err != nil {
		t.Fatalf("CreateProfile: %v", err)
	}
	botSessionID := protocol.SessionID(rand.Text())
	if err := st.AddBotChat(&protocol.Session{
		ID:        botSessionID,
		Label:     "SnapBot",
		Directory: dir,
		Agent:     "claude",
		ProfileID: profile.ID,
		State:     protocol.SessionStateWorking,
		Kind:      protocol.SessionKindChat,
	}, bot.Bot{
		ID:        "bot-snap-1",
		ProfileID: profile.ID,
		Name:      "SnapBot",
		Folder:    dir,
		SessionID: string(botSessionID),
	}); err != nil {
		t.Fatalf("AddBotChat: %v", err)
	}
	log, err := d.chatLog()
	if err != nil {
		t.Fatalf("open the chat log: %v", err)
	}
	t.Cleanup(func() { _ = log.Close() })
	reply := chatlog.Add{ID: "reply-1", Data: chatlog.Assistant{Text: "Snapshot reply first line\nsecond line", At: waitingAt.UnixMilli()}}
	if _, err := log.Chat(string(botSessionID)).Commit(context.Background(), chatlog.Batch{Entries: []chatlog.Change{reply}}); err != nil {
		t.Fatalf("write the bot's reply: %v", err)
	}
	botIdleView := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "ep-bot"},
		Revision: sessionmonitor.Value[uint64]{V: 2},
		Live:     sessionmonitor.Value[bool]{V: true},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateIdle, Since: waitingAt, Updated: waitingAt, Sequence: 2}},
		Turn:     sessionmonitor.Value[sessionmonitor.TurnStamps]{V: sessionmonitor.TurnStamps{OpenedAt: waitingAt}},
	}
	botWorkingLive := botIdleView
	botWorkingLive.Revision.V = 3
	botWorkingLive.State.V = sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: now, Updated: now, Sequence: 3}
	botWorkingLive.Turn.V = sessionmonitor.TurnStamps{OpenedAt: waitingAt, SettledAt: now, SettledBy: sessionmonitor.SettledByUser}
	d.monitors().setSnapshot(botSessionID, botWorkingLive)

	botFact := sessionRuntimeFact(FactSessionStateChanged, botSessionID, botIdleView, "")
	d.botRunEnded(botSessionID, bus.Event{Name: botFact.Name, Subject: botFact.Subject, Payload: json.RawMessage(botFact.Payload)})
	gotBot, found, err := st.BotOfSession(botSessionID)
	if err != nil || !found || gotBot.LastLine.Text != "Snapshot reply first line" {
		t.Fatalf("bot after botRunEnded with carried snapshot = (%+v, found=%t, err=%v), want LastLine=%q", gotBot, found, err, "Snapshot reply first line")
	}
}

func VerifyBusHoldBlocksUnappliedMonitorFactsAndReleasesOnApplyAndForget(t testing.TB, dir string) {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, "hold.db"))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)
	if err := d.eventBus.Start(); err != nil {
		t.Fatalf("eventBus.Start: %v", err)
	}
	t.Cleanup(d.stopEventBus)

	ephemeral := make(chan bus.Event, 16)
	unsub := d.eventBus.Subscribe(bus.All, func(ev bus.Event) { ephemeral <- ev })
	defer unsub()

	durableSeen := make(chan bus.Event, 16)
	if err := d.eventBus.Register("hold-probe", bus.All, func(_ context.Context, ev bus.Event) error {
		durableSeen <- ev
		return nil
	}); err != nil {
		t.Fatalf("Register: %v", err)
	}

	id := protocol.SessionID("held-session")
	st.Add(&protocol.Session{
		ID:        id,
		Label:     "held",
		Directory: dir,
		Agent:     "claude",
		State:     protocol.SessionStateWorking,
		Kind:      protocol.SessionKindTerminal,
	}, "")
	t0 := time.Date(2026, 12, 21, 11, 0, 0, 0, time.UTC)
	initial := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "ep-hold"},
		Revision: sessionmonitor.Value[uint64]{V: 1},
		Live:     sessionmonitor.Value[bool]{V: true},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: t0, Updated: t0, Sequence: 1}},
	}
	r := d.monitors()
	r.mu.Lock()
	r.bindLocked(id, nil, initial, false)
	r.mu.Unlock()

	t1 := t0.Add(time.Second)
	next := initial
	next.Revision.V = 2
	next.State.V = sessionmonitor.StateView{State: protocol.SessionStateWaitingInput, Since: t1, Updated: t1, Sequence: 2, Broadcast: true}
	next.Turn.V = sessionmonitor.TurnStamps{OpenedAt: t1}

	if err := (storeSaver{daemon: d}).SaveRuntime(id, initial, next, nil); err != nil {
		t.Fatalf("SaveRuntime: %v", err)
	}
	if _, err := st.AppendBusEvent(store.BusEvent{Name: FactAskOpened, Subject: "ask-after-save"}, t1); err != nil {
		t.Fatalf("AppendBusEvent: %v", err)
	}

	d.announceCommitted()
	d.eventBus.Wake("hold-probe")

	select {
	case ev := <-ephemeral:
		t.Fatalf("ephemeral subscriber leaked %s (seq %d) ahead of ApplyView", ev.Name, ev.Seq)
	default:
	}
	select {
	case ev := <-durableSeen:
		t.Fatalf("durable consumer leaked %s (seq %d) ahead of ApplyView", ev.Name, ev.Seq)
	default:
	}

	h := &monitorHome{daemon: d}
	h.session.Store(id)
	applied, after := h.ApplyView(next)
	if !applied {
		t.Fatal("ApplyView returned false")
	}
	if after != nil {
		after()
	}

	for _, wantName := range []string{FactSessionStateChanged, FactAskOpened} {
		select {
		case ev := <-ephemeral:
			if ev.Name != wantName {
				t.Fatalf("ephemeral got %s, want %s", ev.Name, wantName)
			}
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("ephemeral did not receive %s after ApplyView", wantName)
		}
		select {
		case ev := <-durableSeen:
			if ev.Name != wantName {
				t.Fatalf("durable got %s, want %s", ev.Name, wantName)
			}
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("durable did not receive %s after ApplyView", wantName)
		}
	}

	t2 := t1.Add(time.Second)
	aborted := next
	aborted.Revision.V = 3
	aborted.State.V = sessionmonitor.StateView{State: protocol.SessionStateIdle, Since: t2, Updated: t2, Sequence: 3, Broadcast: true}
	if err := (storeSaver{daemon: d}).SaveRuntime(id, next, aborted, nil); err != nil {
		t.Fatalf("second SaveRuntime: %v", err)
	}
	if _, err := st.AppendBusEvent(store.BusEvent{Name: FactAskOpened, Subject: "ask-after-forget"}, t2); err != nil {
		t.Fatalf("second AppendBusEvent: %v", err)
	}
	d.announceCommitted()
	select {
	case ev := <-ephemeral:
		t.Fatalf("ephemeral leaked %s before forgetMonitor", ev.Name)
	default:
	}

	t3 := t2.Add(time.Second)
	replacement := aborted
	replacement.Epoch.V = "ep-2"
	replacement.Revision.V = 1
	replacement.State.V = sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: t3, Updated: t3, Sequence: 1, Broadcast: true}
	if err := (storeSaver{daemon: d}).SaveRuntime(id, aborted, replacement, nil); err != nil {
		t.Fatalf("replacement epoch SaveRuntime: %v", err)
	}
	if announce := (storeSaver{daemon: d}).ReleaseSave(id, "ep-1", math.MaxUint64); announce != nil {
		announce()
	}
	staleHome := &monitorHome{daemon: d, monitor: &sessionmonitor.Monitor{}}
	staleHome.session.Store(id)
	if _, staleAfter := staleHome.ApplyView(aborted); staleAfter != nil {
		staleAfter()
	}
	d.announceCommitted()
	for _, wantName := range []string{FactSessionStateChanged, FactAskOpened} {
		select {
		case ev := <-ephemeral:
			if ev.Name != wantName {
				t.Fatalf("ephemeral after releasing stale epoch got %s, want %s", ev.Name, wantName)
			}
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("ephemeral did not receive stale-epoch %s after releasing ep-1", wantName)
		}
	}
	select {
	case ev := <-ephemeral:
		t.Fatalf("stale epoch release prematurely leaked replacement epoch event %s (seq %d)", ev.Name, ev.Seq)
	default:
	}

	d.forgetMonitor(id)
	select {
	case ev := <-ephemeral:
		if ev.Name != FactSessionStateChanged {
			t.Fatalf("ephemeral after forgetMonitor got %s, want %s", ev.Name, FactSessionStateChanged)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("ephemeral did not receive replacement epoch %s after forgetMonitor", FactSessionStateChanged)
	}
}

func VerifyCanonicalRuntimeViewAcrossSources(t testing.TB, dir string) {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, "canonical.db"))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)

	if _, ok := d.sessionRuntimeView("missing-session"); ok {
		t.Fatal("sessionRuntimeView(missing) returned ok=true, want false")
	}

	t0 := time.Date(2026, 12, 21, 9, 0, 0, 0, time.UTC)
	unboundID := protocol.SessionID("unbound-stored")
	st.Add(&protocol.Session{
		ID:        unboundID,
		Label:     "unbound",
		Directory: dir,
		Agent:     "claude",
		State:     protocol.SessionStateLaunching,
		Kind:      protocol.SessionKindTerminal,
	}, "")
	if _, _, err := st.SaveSessionRuntimeBundle(unboundID, store.SessionRuntimeBundle{
		Runtime: &store.SessionRuntimeState{
			Live:             true,
			State:            protocol.SessionStateWaitingInput,
			Since:            t0,
			Updated:          t0,
			Turn:             store.TurnStamps{OpenedAt: t0},
			Branch:           git.BranchInfo{Branch: "stored-branch"},
			HarnessTitle:     "Stored Title",
			NotificationStop: true,
		},
		ExitScreen: &store.SessionExitWrite{
			Screen: store.SessionExitScreen{SessionID: unboundID, Text: "exit-msg", Cols: 80, Rows: 24, ExitCode: 7},
			At:     t0,
		},
	}, nil, t0, nil); err != nil {
		t.Fatalf("SaveSessionRuntimeBundle(unbound): %v", err)
	}

	unboundView, ok := d.sessionRuntimeView(unboundID)
	if !ok {
		t.Fatal("sessionRuntimeView(unbound) returned ok=false, want true")
	}
	if !unboundView.Live.V || unboundView.State.V.State != protocol.SessionStateWaitingInput || unboundView.Branch.V.Branch != "stored-branch" || unboundView.HarnessTitle.V != "Stored Title" || !unboundView.NotificationStop.V || unboundView.Exit.V == nil || unboundView.Exit.V.Code != 7 {
		t.Fatalf("unbound stored view = %+v, want stored fields preserved", unboundView)
	}
	if _, err := st.CloseSession(unboundID, store.SessionClose{By: who.User()}, t0.Add(time.Second)); err != nil {
		t.Fatalf("CloseSession(unbound): %v", err)
	}
	if exit := d.sessionExit(unboundID); exit == nil || exit.Code != 7 {
		t.Fatalf("sessionExit after closing unbound session = %+v, want exit code 7", exit)
	}

	remoteID := protocol.SessionID("remote-session")
	st.Add(&protocol.Session{
		ID:        remoteID,
		Label:     "remote",
		Directory: dir,
		Agent:     "claude",
		State:     protocol.SessionStateLaunching,
		Kind:      protocol.SessionKindTerminal,
		Host:      protocol.Ptr("outpost-1"),
	}, "")
	t1 := t0.Add(time.Minute)
	remoteView := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "outpost-ep"},
		Revision: sessionmonitor.Value[uint64]{V: 2},
		Live:     sessionmonitor.Value[bool]{V: true},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: t1, Updated: t1, Sequence: 2}},
	}
	if !d.applyHomeView(remoteID, remoteView, "outpost-1", nil) {
		t.Fatal("applyHomeView returned false")
	}
	gotRemote, ok := d.sessionRuntimeView(remoteID)
	if !ok || !gotRemote.Live.V || gotRemote.State.V.State != protocol.SessionStateWorking || gotRemote.Revision.V != 2 {
		t.Fatalf("remote sessionRuntimeView = (%+v, %t), want working rev=2 live=true", gotRemote, ok)
	}

	copiedID := protocol.SessionID("copied-outpost")
	copiedInit := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: "copied-ep"},
		Revision: sessionmonitor.Value[uint64]{V: 1},
		Live:     sessionmonitor.Value[bool]{V: true},
		State:    sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{State: protocol.SessionStateWorking, Since: t0, Updated: t0, Sequence: 1}},
	}
	r := d.monitors()
	r.mu.Lock()
	r.bindLocked(copiedID, nil, copiedInit, true)
	r.mu.Unlock()
	copiedNext := copiedInit
	copiedNext.Revision.V = 2
	copiedNext.State.V = sessionmonitor.StateView{State: protocol.SessionStateIdle, Since: t1, Updated: t1, Sequence: 2}
	h := &monitorHome{daemon: d}
	h.session.Store(copiedID)
	if applied, _ := h.ApplyView(copiedNext); !applied {
		t.Fatal("copied ApplyView returned false")
	}
	gotCopied, ok := d.sessionRuntimeView(copiedID)
	if !ok || gotCopied.State.V.State != protocol.SessionStateIdle || gotCopied.Revision.V != 2 {
		t.Fatalf("copied outpost sessionRuntimeView = (%+v, %t), want idle rev=2 in lockstep with binding.applied", gotCopied, ok)
	}
}

func VerifyInstructionsVersionTracksCrewPrimingAndNotebookRoot(t testing.TB, dir string) {
	t.Helper()
	st, err := store.NewWithDB(filepath.Join(dir, store.HomeDBFileName))
	if err != nil {
		t.Fatalf("store.NewWithDB: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })

	d := newForTestingOn(t, filepath.Join(dir, "attn.sock"), st)
	d.outpost.mu.Lock()
	d.installEnrollmentLocked(enrollment.Status{Role: enrollment.RoleHome})
	d.outpost.mu.Unlock()
	d.home.Start(d)
	d.ensureCrewCollections()
	d.ensureChiefs()

	profs, err := st.ListProfiles(false)
	if err != nil || len(profs) == 0 {
		t.Fatalf("ListProfiles: %v (len=%d)", err, len(profs))
	}
	profileID := profs[0].ID

	schema, err := d.crewCollection()
	if err != nil {
		t.Fatalf("crewCollection: %v", err)
	}
	members, docs, err := d.readCrewMembers()
	if err != nil || len(members) == 0 {
		t.Fatalf("readCrewMembers: %v (len=%d)", err, len(members))
	}
	var member crew.Member
	var rev int64
	for _, m := range members {
		if m.Chief && m.ProfileID == profileID {
			member = m
			rev = docs[m.ID].Rev
			break
		}
	}
	if member.ID == "" {
		t.Fatal("expected Chief member for default profile")
	}

	sessionID := protocol.SessionID("crew-chief-version-check")
	st.Add(&protocol.Session{
		ID:        sessionID,
		Label:     "Chief",
		Directory: dir,
		Agent:     "claude",
		ProfileID: profileID,
		Kind:      protocol.SessionKindChat,
	}, "")

	saveMember := func(m crew.Member) {
		t.Helper()
		nextRev, err := d.writeCrewMember(*schema, m, rev)
		if err != nil {
			t.Fatalf("writeCrewMember: %v", err)
		}
		rev = nextRev
	}

	member.BindingSession = sessionID
	member.CWD = filepath.Join(dir, "cwd-a")
	member.AwarenessDirs = []string{filepath.Join(dir, "aware-a")}
	member.FirstDay = &crew.FirstDay{Onboarding: protocol.OnboardingPathTour}
	saveMember(member)

	base := d.instructionsVersion(sessionID, "")

	member.CWD = filepath.Join(dir, "cwd-b")
	saveMember(member)
	afterCWD := d.instructionsVersion(sessionID, "")
	if afterCWD == base {
		t.Fatalf("instructionsVersion did not change when crew CWD changed (%d)", base)
	}

	member.AwarenessDirs = []string{filepath.Join(dir, "aware-a"), filepath.Join(dir, "aware-b")}
	saveMember(member)
	afterAwareness := d.instructionsVersion(sessionID, "")
	if afterAwareness == afterCWD {
		t.Fatalf("instructionsVersion did not change when crew AwarenessDirs changed (%d)", afterCWD)
	}

	member.FirstDay = nil
	saveMember(member)
	afterOnboarding := d.instructionsVersion(sessionID, "")
	if afterOnboarding == afterAwareness {
		t.Fatalf("instructionsVersion did not change when Chief PendingOnboarding cleared (%d)", afterAwareness)
	}

	if err := d.profileStore(profileID).SetSetting(setting.NotebookRoot.Key, filepath.Join(dir, "notebook-b")); err != nil {
		t.Fatalf("SetSetting(NotebookRoot): %v", err)
	}
	afterNotebook := d.instructionsVersion(sessionID, "")
	if afterNotebook == afterOnboarding {
		t.Fatalf("instructionsVersion did not change when Chief NotebookRoot changed (%d)", afterOnboarding)
	}
	if !instructionSettingKey(setting.NotebookRoot.Key) {
		t.Fatal("instructionSettingKey(NotebookRoot) = false, want true")
	}
}

type WorktreeRemovalCase struct {
	Idle    time.Duration `json:"idle"`
	Unknown bool          `json:"unknown,omitempty"`
	Volume  string        `json:"volume"`
	Holds   []string      `json:"holds,omitempty"`
	Size    int64         `json:"size"`
	Fails   string        `json:"fails,omitempty"`
}

type WorktreeRemovalAnswer struct {
	Action      string        `json:"action"`
	Status      string        `json:"status,omitempty"`
	Reasons     []string      `json:"reasons"`
	EligibleIn  time.Duration `json:"eligible_in,omitempty"`
	Reclaimable int64         `json:"reclaimable,omitempty"`
	Measured    bool          `json:"measured,omitempty"`
}

func PlanWorktreeRemovals(cases []WorktreeRemovalCase, free map[string]uint64, window time.Duration) []WorktreeRemovalAnswer {
	now := time.Date(2026, 12, 25, 12, 0, 0, 0, time.UTC)
	volumes := map[string]worktreeVolumeSpace{"unread": {}}
	for volume, bytes := range free {
		volumes[volume] = worktreeVolumeSpace{free: bytes, known: true}
	}
	var candidates []worktreeRemovalCandidate
	for _, c := range cases {
		candidate := worktreeRemovalCandidate{volume: c.Volume, measure: func() (int64, error) {
			if c.Fails != "" {
				return 0, errors.New(c.Fails)
			}
			return c.Size, nil
		}}
		if !c.Unknown {
			candidate.lastUse = now.Add(-c.Idle)
		}
		for _, why := range c.Holds {
			candidate.holds = append(candidate.holds, worktreeHold{status: store.WorktreeSweepKeptDirty, why: why})
		}
		candidates = append(candidates, candidate)
	}
	var answers []WorktreeRemovalAnswer
	for _, decision := range planWorktreeRemovals(candidates, volumes, now, window) {
		answer := WorktreeRemovalAnswer{Action: string(decision.action), Status: string(decision.status), Reasons: decision.reasons, Reclaimable: decision.reclaimable, Measured: decision.measured}
		if !decision.eligibleAt.IsZero() {
			answer.EligibleIn = decision.eligibleAt.Sub(now)
		}
		answers = append(answers, answer)
	}
	return answers
}

type WorktreeSweepCase struct {
	CreatedAt      string   `json:"created_at,omitempty"`
	LastActivityAt string   `json:"last_activity_at,omitempty"`
	ObservedAt     string   `json:"observed_at,omitempty"`
	PinnedAt       string   `json:"pinned_at,omitempty"`
	RefreshError   string   `json:"refresh_error,omitempty"`
	Branch         string   `json:"branch,omitempty"`
	HeadSHA        string   `json:"head_sha,omitempty"`
	MergedSignal   string   `json:"merged_signal,omitempty"`
	Detached       bool     `json:"detached,omitempty"`
	Prunable       bool     `json:"prunable,omitempty"`
	Locked         bool     `json:"locked,omitempty"`
	DirtyFiles     int      `json:"dirty_files,omitempty"`
	Stashes        int      `json:"stashes,omitempty"`
	Unpushed       int      `json:"unpushed,omitempty"`
	Sessions       []string `json:"sessions,omitempty"`
	SeedOwned      bool     `json:"seed_owned,omitempty"`
	Integration    string   `json:"integration,omitempty"`
}

type WorktreeSweepAnswer struct {
	Status string `json:"status"`
	Reason string `json:"reason"`
	At     string `json:"at,omitempty"`
}

// SweepVerdicts gives the verdict before a look into the worktree, nil when it takes a look, and the one after it.
func SweepVerdicts(c WorktreeSweepCase, now time.Time, idleFor time.Duration) (cheap *WorktreeSweepAnswer, looked WorktreeSweepAnswer) {
	const path = "/w/one"
	created, _ := time.Parse(time.RFC3339, c.CreatedAt)
	wt := &store.Worktree{
		Path: path, Branch: c.Branch, CreatedAt: created, PinnedAt: c.PinnedAt, ObservedAt: c.ObservedAt, HeadSHA: c.HeadSHA,
		Detached: c.Detached, Dirty: c.DirtyFiles > 0, DirtyFiles: c.DirtyFiles, Stashes: c.Stashes, Unpushed: c.Unpushed,
		MergedSignal: store.MergedSignal(c.MergedSignal), Prunable: c.Prunable, LastActivityAt: c.LastActivityAt, RefreshError: c.RefreshError,
	}
	facts := sweepContext{liveSessions: map[string][]string{path: c.Sessions}, seedOwned: map[string]bool{path: c.SeedOwned}, integration: c.Integration}
	answer := func(verdict sweepVerdict) WorktreeSweepAnswer {
		out := WorktreeSweepAnswer{Status: string(verdict.Status), Reason: verdict.Reason}
		if !verdict.At.IsZero() {
			out.At = verdict.At.UTC().Format(time.RFC3339)
		}
		return out
	}
	if verdict, decided := cheapWorktreeSweepVerdict(wt, git.WorktreeState{Path: path, Prunable: c.Prunable, Locked: c.Locked}, facts, now, idleFor); decided {
		early := answer(verdict)
		cheap = &early
	}
	return cheap, answer(worktreeSweepVerdict(wt, facts, now, idleFor))
}

type KeptContentsCase struct {
	Status  string `json:"status,omitempty"`
	SweepAt string `json:"sweep_at,omitempty"`
	LastUse string `json:"last_use,omitempty"`
	Save    bool   `json:"save,omitempty"`
	Kept    bool   `json:"kept"`
}

func KeptForContents(c KeptContentsCase, now time.Time) bool {
	lastUse, _ := time.Parse(time.RFC3339Nano, c.LastUse)
	_, kept := keptForContents(&store.Worktree{SweepStatus: store.WorktreeSweepStatus(c.Status), SweepReason: "why", SweepAt: c.SweepAt}, lastUse, now, c.Save)
	return kept
}

type PullRequestDueCase struct {
	Watched  bool   `json:"watched,omitempty"`
	Checked  string `json:"checked,omitempty"`
	Activity string `json:"activity,omitempty"`
	Due      bool   `json:"due"`
}

func PullRequestDue(c PullRequestDueCase, now time.Time) bool {
	return sessionPullRequestDueForWatch(store.SessionPullRequestRecord{StatusCheckedAt: c.Checked, LastActivityAt: c.Activity}, c.Watched, now)
}

type PullRequestObservationCase struct {
	State    string   `json:"state,omitempty"`
	Merged   bool     `json:"merged,omitempty"`
	Checks   []string `json:"checks,omitempty"`
	Decision string   `json:"decision,omitempty"`
	Status   []string `json:"status"`
}

func PullRequestObserved(c PullRequestObservationCase) []string {
	var checks []prreadiness.Check
	for _, state := range c.Checks {
		checks = append(checks, prreadiness.Check{State: state})
	}
	state := sessionPullRequestStateFromObservation(&prreadiness.Observation{State: c.State, Merged: c.Merged})
	return []string{state, sessionPullRequestCIStatus(checks), sessionPullRequestReviewStatus(c.Decision)}
}

type PullRequestNewsCase struct {
	To      string   `json:"to"`
	Event   string   `json:"event"`
	Kind    string   `json:"kind"`
	Details []string `json:"details,omitempty"`
	ID      string   `json:"id"`
	Hint    string   `json:"hint"`
	Text    string   `json:"text"`
}

func PullRequestNews(c PullRequestNewsCase, prID, createdAt string) PullRequestNewsCase {
	to, err := who.ParseAddress(c.To)
	if err != nil {
		panic(err)
	}
	item := pullRequestWatchMailboxItem(store.PullRequestWatch{To: to, PRID: prID, CreatedAt: createdAt}, c.Event, "", pullRequestWatchActionKind(c.Kind), c.Details)
	c.ID, c.Hint, c.Text = item.ID, item.Hint, item.Text
	return c
}

type RepositoryPlacementCase struct {
	Identity     string                  `json:"identity"`
	DefaultClone string                  `json:"default_clone,omitempty"`
	Uses         map[string]int          `json:"uses,omitempty"`
	Scan         protocol.RepositoryScan `json:"scan"`
	Opened       []string                `json:"opened"`
	Landing      []string                `json:"landing"`
	Transport    string                  `json:"transport"`
}

func RepositoryPlacementOf(c RepositoryPlacementCase) RepositoryPlacementCase {
	id, err := git.ParseIdentity(c.Identity)
	if err != nil {
		panic(err)
	}
	_, checkouts := clonesOf(c.Scan, id)
	path, rule := openedClone(id, checkouts, c.DefaultClone, c.Uses)
	c.Opened = []string{path, rule}
	path, rule = landingFolder(c.Scan, id)
	c.Landing = []string{path, rule}
	c.Transport = transportPrefix(c.Scan, id.Host)
	return c
}

type MachinePickCase struct {
	TieTo    string                             `json:"tie_to"`
	Offers   map[string]string                  `json:"offers,omitempty"`
	Readings []protocol.MachineReading          `json:"readings"`
	Scans    map[string]protocol.RepositoryScan `json:"scans"`
	Picked   string                             `json:"picked"`
	Reason   string                             `json:"reason"`
	Refusal  string                             `json:"refusal"`
}

func MachinePickOf(c MachinePickCase, identity string) MachinePickCase {
	id, err := git.ParseIdentity(identity)
	if err != nil {
		panic(err)
	}
	offers := map[string]machineAnswer[struct{}]{}
	for host, refusal := range c.Offers {
		answer := machineAnswer[struct{}]{}
		if refusal != "" {
			answer.err = errors.New(refusal)
		}
		offers[host] = answer
	}
	c.Picked, c.Reason, err = pickMachine(c.Readings, foundRepository{Identity: id, Scans: c.Scans}, c.Offers != nil, offers, c.TieTo)
	if err != nil {
		c.Refusal = err.Error()
	}
	return c
}

func (d *Daemon) PackConversation(agent, id string, files []string, bytes int64) (archive string, err error) {
	conversation := store.SessionConversation{NativeID: id, TranscriptPath: files[0]}
	return conversationArchive(agent, id), d.copyConversation(agent, conversation, files, bytes, time.Now())
}

func (d *Daemon) UnpackConversation(agent, id string, packed []byte) (bytes int64, err error) {
	path := conversationArchive(agent, id)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return 0, err
	}
	if err := os.WriteFile(path, packed, 0o600); err != nil {
		return 0, err
	}
	kept, err := d.readKeptConversationArchive(agent, id)
	if err != nil {
		return 0, err
	}
	return kept.Bytes, d.restoreConversationArchive(path, agent, id, time.Now())
}

// NewWithSessionsOfProfiles is a daemon that holds only a store, with one session for each profile named, and the
// profile's id by its session.
func NewWithSessionsOfProfiles(t testing.TB, names map[protocol.SessionID]string) (*Daemon, map[protocol.SessionID]string) {
	t.Helper()
	d := &Daemon{store: store.New()}
	profiles := map[protocol.SessionID]string{}
	for id, name := range names {
		profile, _, err := d.store.CreateProfile(name)
		if err != nil {
			t.Fatal(err)
		}
		if err := d.store.AddChecked(&protocol.Session{ID: id, ProfileID: profile.ID, Agent: protocol.SessionAgent("claude")}, ""); err != nil {
			t.Fatal(err)
		}
		profiles[id] = profile.ID
	}
	return d, profiles
}

func ArrangeProcesses(table machinevitals.ProcessTable, roots map[int]*protocol.MachineProcessOwner, msg protocol.MachineProcessesMessage) protocol.MachineProcesses {
	return arrangeProcesses(table, roots, msg)
}

func (d *Daemon) IsForeignProcessOwner(owner *protocol.MachineProcessOwner, profileID string) bool {
	return d.isForeignProcessOwner(owner, profileID)
}

func (d *Daemon) RedactForeignProcessOwners(processes protocol.MachineProcesses, profileID string, msg protocol.MachineProcessesMessage) protocol.MachineProcesses {
	return d.redactForeignProcessOwners(processes, profileID, msg)
}

func MachineLinkCommands() map[string]bool { return machineLinkCommands }

func MachineLinkRefusal(cmd string, msg any) error { return machineLinkRefusal(cmd, msg) }

// PluginRules is how the daemon judges what a plugin sends, by the name of the rule, on text. ROOT in a question is root.
func PluginRules(t testing.TB, root string) map[string]func(string) string {
	read := func(question string, into any) {
		t.Helper()
		if err := json.Unmarshal([]byte(question), into); err != nil {
			t.Fatal(err)
		}
	}
	env := map[string]string{"SET": "/set/here", "BLANK": "  ", "PADDED": " /padded ", "RELATIVE": "here"}
	return map[string]func(string) string{
		"first_frame": func(frame string) string {
			id, params, plugin, err := parsePluginHello([]byte(frame))
			switch {
			case !plugin:
				return "a command"
			case err != nil:
				why, _, _ := strings.Cut(err.Error(), ": ")
				return fmt.Sprintf("%s refused: %s", id, why)
			}
			return fmt.Sprintf("%s %q %q %d %q %v", id, params.Name, params.Version, params.Generation, params.Surfaces, params.SurfaceTimeoutsMS)
		},
		"surfaces": func(question string) string {
			var asked struct {
				Surfaces []string
				Timeouts map[string]int64
			}
			read(question, &asked)
			surfaces, err := validatePluginSurfaces(asked.Surfaces)
			if err != nil {
				return err.Error()
			}
			timeouts, err := parseSurfaceTimeouts(surfaces, asked.Timeouts)
			if err != nil {
				return err.Error()
			}
			return fmt.Sprint(timeouts)
		},
		"agent": normalizePluginAgent,
		"capabilities": func(question string) string {
			var asked map[string]bool
			read(question, &asked)
			capabilities, err := validatePluginDriverCapabilities(asked)
			if err != nil {
				return err.Error()
			}
			return fmt.Sprint(capabilities)
		},
		"skill_dirs": func(question string) string {
			var dir pluginSkillDir
			read(question, &dir)
			if err := dir.validate(); err != nil {
				return err.Error()
			}
			return strings.Join(resolvePluginSkillsDirs([]pluginSkillDir{dir}, func(key string) string { return env[key] }, "/home/a"), " ")
		},
		"log_value": func(question string) string { return providerLogValue(strings.Repeat(question, 100)) },
		"rebuildable": func(question string) string {
			var entry worktreeRebuildable
			read(strings.ReplaceAll(question, "ROOT", root), &entry)
			pinned, err := pinRebuildable(filepath.Join(root, "checkout"), []worktreeRebuildable{entry})
			if err != nil {
				return strings.ReplaceAll(err.Error(), root, "ROOT")
			}
			return pinned[0].Path + " " + pinned[0].Sha256
		},
	}
}
