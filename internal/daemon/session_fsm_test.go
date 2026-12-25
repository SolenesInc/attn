package daemon_test

import (
	"context"
	"fmt"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func TestSessionFSMTransitionTable(t *testing.T) {
	phases := []daemon.SessionPhase{
		daemon.SessionPhaseClosed,
		daemon.SessionPhaseLaunching,
		daemon.SessionPhaseLive,
		daemon.SessionPhaseHidden,
		daemon.SessionPhaseRecoverable,
		daemon.SessionPhaseClosing,
	}
	allowed := map[[2]daemon.SessionPhase]bool{
		{daemon.SessionPhaseClosed, daemon.SessionPhaseLaunching}:      true,
		{daemon.SessionPhaseClosed, daemon.SessionPhaseLive}:           true,
		{daemon.SessionPhaseClosed, daemon.SessionPhaseClosing}:        true,
		{daemon.SessionPhaseLaunching, daemon.SessionPhaseLive}:        true,
		{daemon.SessionPhaseLaunching, daemon.SessionPhaseRecoverable}: true,
		{daemon.SessionPhaseLaunching, daemon.SessionPhaseClosing}:     true,
		{daemon.SessionPhaseLaunching, daemon.SessionPhaseClosed}:      true,
		{daemon.SessionPhaseLive, daemon.SessionPhaseHidden}:           true,
		{daemon.SessionPhaseLive, daemon.SessionPhaseRecoverable}:      true,
		{daemon.SessionPhaseLive, daemon.SessionPhaseClosing}:          true,
		{daemon.SessionPhaseLive, daemon.SessionPhaseClosed}:           true,
		{daemon.SessionPhaseHidden, daemon.SessionPhaseLive}:           true,
		{daemon.SessionPhaseHidden, daemon.SessionPhaseRecoverable}:    true,
		{daemon.SessionPhaseHidden, daemon.SessionPhaseClosing}:        true,
		{daemon.SessionPhaseHidden, daemon.SessionPhaseClosed}:         true,
		{daemon.SessionPhaseRecoverable, daemon.SessionPhaseLaunching}: true,
		{daemon.SessionPhaseRecoverable, daemon.SessionPhaseLive}:      true,
		{daemon.SessionPhaseRecoverable, daemon.SessionPhaseHidden}:    true,
		{daemon.SessionPhaseRecoverable, daemon.SessionPhaseClosing}:   true,
		{daemon.SessionPhaseRecoverable, daemon.SessionPhaseClosed}:    true,
		{daemon.SessionPhaseClosing, daemon.SessionPhaseClosed}:        true,
	}

	for _, from := range phases {
		for _, to := range phases {
			want := allowed[[2]daemon.SessionPhase{from, to}]
			if got := daemon.CanTransitionSessionPhase(from, to); got != want {
				t.Errorf("CanTransitionSessionPhase(%s, %s) = %v, want %v", from, to, got, want)
			}

			fsm := daemon.NewSessionFSMHarness()
			id := protocol.SessionID(fmt.Sprintf("sess-%s-to-%s", from, to))
			if from != daemon.SessionPhaseClosed {
				fsm.SeedPhase(id, from)
			}
			err := fsm.Transition(id, to)
			if want && err != nil {
				t.Errorf("Transition(%s -> %s) failed: %v", from, to, err)
			}
			if !want && err == nil {
				t.Errorf("Transition(%s -> %s) succeeded, want rejection", from, to)
			}
			gotPhase, _ := fsm.Phase(id)
			if want && gotPhase != to {
				t.Errorf("after %s -> %s, Phase = %s, want %s", from, to, gotPhase, to)
			}
			if !want && gotPhase != from {
				t.Errorf("after rejected %s -> %s, Phase = %s, want unchanged %s", from, to, gotPhase, from)
			}
		}
	}
}

func TestSessionFSMEnforcesLaunchClosingAndResumeGuards(t *testing.T) {
	fsm := daemon.NewSessionFSMHarness()
	id := protocol.SessionID("sess-fsm-guards")

	_, endLaunch, err := fsm.BeginLaunch(context.Background(), id)
	if err != nil {
		t.Fatalf("BeginLaunch from closed: %v", err)
	}
	if phase, known := fsm.Phase(id); !known || phase != daemon.SessionPhaseLaunching {
		t.Fatalf("Phase during launch = (%s, %v), want (launching, true)", phase, known)
	}
	if err := fsm.MarkLive(id); err != nil {
		t.Fatalf("MarkLive while BeginLaunch still active: %v", err)
	}
	if got := fsm.ObserveRuntimePhase(id, daemon.SessionPhaseLive); got != daemon.SessionPhaseLaunching {
		t.Fatalf("ObserveRuntimePhase before BeginLaunch end = %s, want launching", got)
	}
	if _, err := fsm.AcquireTeardownLock(id); err == nil || !strings.Contains(err.Error(), "launching") {
		t.Fatalf("AcquireTeardownLock before BeginLaunch end = %v, want launching refusal", err)
	}
	fsm.SyncMonitorLiveness(id, true, false)
	if phase, _ := fsm.Phase(id); phase != daemon.SessionPhaseLive {
		t.Fatalf("SyncMonitorLiveness before BeginLaunch end demoted phase to %s, want live", phase)
	}
	endLaunch()
	if got := fsm.ObserveRuntimePhase(id, daemon.SessionPhaseLive); got != daemon.SessionPhaseLive {
		t.Fatalf("ObserveRuntimePhase after BeginLaunch end = %s, want live", got)
	}
	if err := fsm.MarkClosed(id); err != nil {
		t.Fatalf("MarkClosed: %v", err)
	}

	ctx, endLaunch, err := fsm.BeginLaunch(context.Background(), id)
	if err != nil {
		t.Fatalf("BeginLaunch from closed: %v", err)
	}
	if phase, known := fsm.Phase(id); !known || phase != daemon.SessionPhaseLaunching {
		t.Fatalf("Phase during launch = (%s, %v), want (launching, true)", phase, known)
	}
	if _, _, err := fsm.BeginLaunch(context.Background(), id); err == nil {
		t.Fatal("second BeginLaunch while Launching succeeded, want rejection")
	}
	if _, _, ok := fsm.TryResumeLaunch(context.Background(), id); ok {
		t.Fatal("TryResumeLaunch while active launch is running succeeded, want false")
	}
	if _, err := fsm.AcquireTeardownLock(id); err == nil || !strings.Contains(err.Error(), "launching") {
		t.Fatalf("AcquireTeardownLock while launching = %v, want launching refusal", err)
	}

	endLaunch()
	resumeCtx, endResume, ok := fsm.TryResumeLaunch(context.Background(), id)
	if !ok {
		t.Fatal("TryResumeLaunch on idle failed launch returned false, want true")
	}
	if err := fsm.MarkLive(id); err != nil {
		t.Fatalf("MarkLive after launch: %v", err)
	}
	endResume()
	if resumeCtx.Err() == nil || ctx.Err() == nil {
		t.Fatal("completed launch contexts were not canceled on end")
	}

	if _, _, err := fsm.BeginLaunch(context.Background(), id); err == nil {
		t.Fatal("BeginLaunch while Live succeeded, want rejection")
	}
	if _, _, ok := fsm.TryResumeLaunch(context.Background(), id); ok {
		t.Fatal("TryResumeLaunch while Live succeeded, want false")
	}

	if err := fsm.MarkHidden(id); err != nil {
		t.Fatalf("Live -> Hidden: %v", err)
	}
	if _, _, err := fsm.BeginLaunch(context.Background(), id); err == nil {
		t.Fatal("BeginLaunch while Hidden succeeded, want rejection")
	}
	_, endAttached, err := fsm.BeginAttachedRun(context.Background(), id)
	if err != nil {
		t.Fatalf("BeginAttachedRun while Hidden: %v", err)
	}
	if phase, _ := fsm.Phase(id); phase != daemon.SessionPhaseHidden {
		t.Fatalf("Phase during attached run on Hidden = %s, want hidden", phase)
	}
	if err := fsm.MarkLive(id); err != nil {
		t.Fatalf("Hidden -> Live: %v", err)
	}
	endAttached()

	if err := fsm.MarkRecoverable(id); err != nil {
		t.Fatalf("Live -> Recoverable: %v", err)
	}
	_, endRevive, err := fsm.BeginLaunch(context.Background(), id)
	if err != nil {
		t.Fatalf("BeginLaunch from Recoverable: %v", err)
	}
	if err := fsm.MarkLive(id); err != nil {
		t.Fatalf("Recoverable -> Launching -> Live: %v", err)
	}
	endRevive()

	done, already, finishClose, err := fsm.BeginClosing(id)
	if err != nil || already {
		t.Fatalf("BeginClosing from Live = (already=%v, err=%v), want (false, nil)", already, err)
	}
	if _, _, err := fsm.BeginLaunch(context.Background(), id); err == nil {
		t.Fatal("BeginLaunch while Closing succeeded, want rejection")
	}
	if err := fsm.MarkLive(id); err == nil {
		t.Fatal("MarkLive while Closing succeeded, want rejection")
	}
	if err := fsm.MarkHidden(id); err == nil {
		t.Fatal("MarkHidden while Closing succeeded, want rejection")
	}
	if err := fsm.MarkRecoverable(id); err == nil {
		t.Fatal("MarkRecoverable while Closing succeeded, want rejection")
	}
	if err := fsm.MarkClosed(id); err == nil {
		t.Fatal("MarkClosed directly while Closing teardown is in flight succeeded, want rejection")
	}
	if _, err := fsm.AcquireTeardownLock(id); err == nil || !strings.Contains(err.Error(), "closing") {
		t.Fatalf("AcquireTeardownLock while Closing = %v, want closing refusal", err)
	}

	finishClose()
	<-done
	if phase, known := fsm.Phase(id); known || phase != daemon.SessionPhaseClosed {
		t.Fatalf("Phase after finishClose = (%s, %v), want (closed, false)", phase, known)
	}
	if got := fsm.EntryCount(); got != 0 {
		t.Fatalf("EntryCount after close GC = %d, want 0", got)
	}

	_, endResumed, err := fsm.BeginLaunch(context.Background(), id)
	if err != nil {
		t.Fatalf("resume BeginLaunch after Closing completed: %v", err)
	}
	if err := fsm.MarkLive(id); err != nil {
		t.Fatalf("resume Launching -> Live: %v", err)
	}
	endResumed()
	if err := fsm.MarkClosed(id); err != nil {
		t.Fatalf("MarkClosed from Live: %v", err)
	}
	if got := fsm.EntryCount(); got != 0 {
		t.Fatalf("EntryCount after final MarkClosed = %d, want 0", got)
	}
}

func TestSessionFSMBeginClosingCancelsActiveLaunch(t *testing.T) {
	fsm := daemon.NewSessionFSMHarness()
	id := protocol.SessionID("sess-cancel-on-close")

	launchCtx, endLaunch, err := fsm.BeginLaunch(context.Background(), id)
	if err != nil {
		t.Fatalf("BeginLaunch: %v", err)
	}
	done, already, finishClose, err := fsm.BeginClosing(id)
	if err != nil || already {
		t.Fatalf("BeginClosing while Launching = (already=%v, err=%v), want (false, nil)", already, err)
	}
	select {
	case <-launchCtx.Done():
	default:
		t.Fatal("BeginClosing did not cancel active launch context")
	}
	endLaunch()
	finishClose()
	<-done
	if phase, _ := fsm.Phase(id); phase != daemon.SessionPhaseClosed {
		t.Fatalf("Phase after launch cancel + close = %s, want closed", phase)
	}
}

func TestSessionFSMConcurrentLaunchCloseResume(t *testing.T) {
	fsm := daemon.NewSessionFSMHarness()
	id := protocol.SessionID("sess-concurrent-fsm")

	for range 25 {
		launchCtx, endLaunch, err := fsm.BeginLaunch(context.Background(), id)
		if err != nil {
			t.Fatalf("BeginLaunch: %v", err)
		}

		launchStarted := make(chan struct{})
		closeDone := make(chan bool, 1)
		var wg sync.WaitGroup
		wg.Add(2)

		go func() {
			defer wg.Done()
			close(launchStarted)
			<-launchCtx.Done()
			endLaunch()
		}()

		go func() {
			defer wg.Done()
			<-launchStarted
			unlock, dropped := fsm.AcquireClose(
				id,
				func() bool {
					phase, _ := fsm.Phase(id)
					return phase == daemon.SessionPhaseLaunching
				},
				func() {
					if err := fsm.MarkClosed(id); err != nil {
						t.Errorf("dropLaunch MarkClosed: %v", err)
					}
				},
			)
			if unlock != nil {
				unlock()
			}
			closeDone <- dropped
		}()

		wg.Wait()
		if !<-closeDone {
			t.Fatal("AcquireClose did not drop the canceled launch")
		}
		if phase, _ := fsm.Phase(id); phase != daemon.SessionPhaseClosed {
			t.Fatalf("Phase after canceled launch = %s, want closed", phase)
		}

		_, endResumed, err := fsm.BeginLaunch(context.Background(), id)
		if err != nil {
			t.Fatalf("resume BeginLaunch: %v", err)
		}
		if err := fsm.MarkLive(id); err != nil {
			t.Fatalf("resume MarkLive: %v", err)
		}
		endResumed()

		teardownDone, already, finishTeardown, err := fsm.BeginClosing(id)
		if err != nil || already {
			t.Fatalf("BeginClosing: already=%v err=%v", already, err)
		}
		waiterDone := make(chan struct{})
		go func() {
			defer close(waiterDone)
			fsm.WaitForTeardown(id)
		}()
		if _, _, err := fsm.BeginLaunch(context.Background(), id); err == nil {
			t.Fatal("resume BeginLaunch succeeded while Closing teardown was in flight")
		}
		finishTeardown()
		<-teardownDone
		<-waiterDone
	}

	if got := fsm.EntryCount(); got != 0 {
		t.Fatalf("EntryCount after concurrent cycles = %d, want 0", got)
	}
}

func TestSessionRuntimeLiveRemoteAndRecoverableChats(t *testing.T) {
	cases := []struct {
		name  string
		facts daemon.SessionLivenessFacts
		want  bool
	}{
		{
			name:  "closed session is never live",
			facts: daemon.SessionLivenessFacts{Open: false, Kind: protocol.SessionKindChat, HasView: true, ViewLive: true},
			want:  false,
		},
		{
			name:  "closing chat is never live",
			facts: daemon.SessionLivenessFacts{Open: true, Closing: true, Kind: protocol.SessionKindChat, HasView: true, ViewLive: true},
			want:  false,
		},
		{
			name:  "launching chat is never live",
			facts: daemon.SessionLivenessFacts{Open: true, HasLaunch: true, Kind: protocol.SessionKindChat, HasView: true, ViewLive: true},
			want:  false,
		},
		{
			name:  "local chat with live view is live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, State: protocol.SessionStateIdle, HasView: true, ViewLive: true},
			want:  true,
		},
		{
			name:  "local chat without view and non-recoverable is live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, State: protocol.SessionStateIdle},
			want:  true,
		},
		{
			name:  "local chat with non-live view is not live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, State: protocol.SessionStateIdle, HasView: true, ViewLive: false},
			want:  false,
		},
		{
			name:  "local chat in recoverable state without view is not live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, State: protocol.SessionStateRecoverable},
			want:  false,
		},
		{
			name:  "local chat in recoverable state even with live view is not live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, State: protocol.SessionStateRecoverable, HasView: true, ViewLive: true},
			want:  false,
		},
		{
			name:  "remote chat with live view is live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, Host: "outpost-1", State: protocol.SessionStateIdle, HasView: true, ViewLive: true},
			want:  true,
		},
		{
			name:  "remote chat with non-live view is not live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, Host: "outpost-1", State: protocol.SessionStateIdle, HasView: true, ViewLive: false, RuntimeLive: true},
			want:  false,
		},
		{
			name:  "remote chat with no view and RuntimeLive false is not live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, Host: "outpost-1", State: protocol.SessionStateIdle, HasView: false, RuntimeLive: false},
			want:  false,
		},
		{
			name:  "remote chat with no view and RuntimeLive true is live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, Host: "outpost-1", State: protocol.SessionStateIdle, HasView: false, RuntimeLive: true},
			want:  true,
		},
		{
			name:  "remote chat in recoverable state is not live even when RuntimeLive true",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindChat, Host: "outpost-1", State: protocol.SessionStateRecoverable, HasView: false, RuntimeLive: true},
			want:  false,
		},
		{
			name:  "local terminal with live PTY is live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindTerminal, State: protocol.SessionStateWorking, HasLivePTY: true},
			want:  true,
		},
		{
			name:  "local terminal in recoverable state is not live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindTerminal, State: protocol.SessionStateRecoverable, HasLivePTY: true},
			want:  false,
		},
		{
			name:  "remote terminal follows view then runtime live",
			facts: daemon.SessionLivenessFacts{Open: true, Kind: protocol.SessionKindTerminal, Host: "outpost-1", State: protocol.SessionStateIdle, HasView: true, ViewLive: false, RuntimeLive: true},
			want:  false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := daemon.SessionRuntimeLive(tc.facts); got != tc.want {
				t.Errorf("SessionRuntimeLive(%+v) = %v, want %v", tc.facts, got, tc.want)
			}
		})
	}
}

func TestSessionPhaseAndClaimsReflectRemoteAndRecoverableChatLiveness(t *testing.T) {
	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	profileID := h.DefaultProfileID(t)
	ctx := context.Background()

	remoteDead := &protocol.Session{
		ID:        "remote-chat-dead",
		Label:     "remote-dead",
		Agent:     string(fakeagent.Codex),
		Kind:      protocol.SessionKindChat,
		Host:      protocol.Ptr("outpost-1"),
		Directory: "/remote/shop",
		ProfileID: profileID,
		State:     protocol.SessionStateIdle,
	}
	if err := h.AddSessionWithRuntime(remoteDead, true, false); err != nil {
		t.Fatal(err)
	}
	if phase := h.SessionPhase(ctx, remoteDead.ID); phase != daemon.SessionPhaseRecoverable {
		t.Fatalf("remote chat with RuntimeLive=false phase = %s, want recoverable", phase)
	}
	if h.SessionLive(ctx, remoteDead.ID) {
		t.Fatal("remote chat with RuntimeLive=false reported SessionLive=true")
	}
	if holds, err := h.ClaimHolds(remoteDead.ID); err != nil || holds {
		t.Fatalf("remote chat with RuntimeLive=false ClaimHolds = (%v, %v), want (false, nil)", holds, err)
	}

	h.ApplyRemoteView(remoteDead.ID, protocol.SessionStateIdle, true, 1)
	if phase := h.SessionPhase(ctx, remoteDead.ID); phase != daemon.SessionPhaseLive {
		t.Fatalf("remote chat after live view phase = %s, want live", phase)
	}
	if !h.SessionLive(ctx, remoteDead.ID) {
		t.Fatal("remote chat after live view reported SessionLive=false")
	}
	if holds, err := h.ClaimHolds(remoteDead.ID); err != nil || !holds {
		t.Fatalf("remote chat after live view ClaimHolds = (%v, %v), want (true, nil)", holds, err)
	}

	h.ApplyRemoteView(remoteDead.ID, protocol.SessionStateIdle, false, 2)
	if phase := h.SessionPhase(ctx, remoteDead.ID); phase != daemon.SessionPhaseRecoverable {
		t.Fatalf("remote chat after ViewLive=false phase = %s, want recoverable", phase)
	}
	if h.SessionLive(ctx, remoteDead.ID) {
		t.Fatal("remote chat after ViewLive=false reported SessionLive=true")
	}
	if holds, err := h.ClaimHolds(remoteDead.ID); err != nil || holds {
		t.Fatalf("remote chat after ViewLive=false ClaimHolds = (%v, %v), want (false, nil)", holds, err)
	}

	localRecoverable := &protocol.Session{
		ID:        "local-chat-recoverable",
		Label:     "local-rec",
		Agent:     string(fakeagent.Codex),
		Kind:      protocol.SessionKindChat,
		Directory: t.TempDir(),
		ProfileID: profileID,
		State:     protocol.SessionStateRecoverable,
	}
	if err := h.AddSessionWithRuntime(localRecoverable, true, true); err != nil {
		t.Fatal(err)
	}
	if phase := h.SessionPhase(ctx, localRecoverable.ID); phase != daemon.SessionPhaseRecoverable {
		t.Fatalf("local recoverable chat phase = %s, want recoverable", phase)
	}
	if h.SessionLive(ctx, localRecoverable.ID) {
		t.Fatal("local recoverable chat reported SessionLive=true")
	}
	if holds, err := h.ClaimHolds(localRecoverable.ID); err != nil || holds {
		t.Fatalf("local recoverable chat ClaimHolds = (%v, %v), want (false, nil)", holds, err)
	}

	localLive := &protocol.Session{
		ID:        "local-chat-live",
		Label:     "local-live",
		Agent:     string(fakeagent.Codex),
		Kind:      protocol.SessionKindChat,
		Directory: t.TempDir(),
		ProfileID: profileID,
		State:     protocol.SessionStateIdle,
	}
	if err := h.AddSessionWithRuntime(localLive, true, true); err != nil {
		t.Fatal(err)
	}
	if phase := h.SessionPhase(ctx, localLive.ID); phase != daemon.SessionPhaseLive {
		t.Fatalf("local live chat phase = %s, want live", phase)
	}
	if !h.SessionLive(ctx, localLive.ID) {
		t.Fatal("local live chat reported SessionLive=false")
	}
	if holds, err := h.ClaimHolds(localLive.ID); err != nil || !holds {
		t.Fatalf("local live chat ClaimHolds = (%v, %v), want (true, nil)", holds, err)
	}

	launching := &protocol.Session{
		ID:        "chat-still-launching",
		Label:     "launching",
		Agent:     string(fakeagent.Codex),
		Kind:      protocol.SessionKindChat,
		Directory: t.TempDir(),
		ProfileID: profileID,
		State:     protocol.SessionStateLaunching,
	}
	if err := h.AddStoredLaunch(launching); err != nil {
		t.Fatal(err)
	}
	if _, err := h.PrepareSessionTeardown(launching.ID); err == nil || !strings.Contains(err.Error(), "launching") {
		t.Fatalf("PrepareSessionTeardown while launching = %v, want launching error", err)
	}

	finishClosing, err := h.BeginSessionClosing(localLive.ID)
	if err != nil {
		t.Fatalf("BeginSessionClosing: %v", err)
	}
	defer finishClosing()
	if _, err := h.PrepareSessionTeardown(localLive.ID); err == nil || !strings.Contains(err.Error(), "closing") {
		t.Fatalf("PrepareSessionTeardown while closing = %v, want closing error", err)
	}
}

func TestSessionFSMHiddenMonitorLivenessAndAttachedRuns(t *testing.T) {
	fsm := daemon.NewSessionFSMHarness()
	id := protocol.SessionID("sess-hidden-monitor")

	fsm.SeedPhase(id, daemon.SessionPhaseHidden)
	fsm.SyncMonitorLiveness(id, true, true)
	if phase, _ := fsm.Phase(id); phase != daemon.SessionPhaseRecoverable {
		t.Fatalf("SyncMonitorLiveness(recoverable=true) from Hidden = %s, want recoverable", phase)
	}
	fsm.SyncMonitorLiveness(id, false, true)
	if phase, _ := fsm.Phase(id); phase != daemon.SessionPhaseHidden {
		t.Fatalf("SyncMonitorLiveness(recoverable=false, hidden=true) from Recoverable = %s, want hidden", phase)
	}
	if err := fsm.MarkRecoverable(id); err != nil {
		t.Fatalf("MarkRecoverable from Hidden: %v", err)
	}
	if got := fsm.ObserveRuntimePhase(id, daemon.SessionPhaseHidden); got != daemon.SessionPhaseHidden {
		t.Fatalf("ObserveRuntimePhase(Hidden) from Recoverable = %s, want hidden", got)
	}

	_, endAttached, err := fsm.BeginAttachedRun(context.Background(), id)
	if err != nil {
		t.Fatalf("BeginAttachedRun while Hidden: %v", err)
	}
	defer endAttached()
	if got := fsm.ObserveRuntimePhase(id, daemon.SessionPhaseHidden); got != daemon.SessionPhaseHidden {
		t.Fatalf("ObserveRuntimePhase during attached run on Hidden = %s, want hidden", got)
	}
	unlock, err := fsm.AcquireTeardownLock(id)
	if err != nil {
		t.Fatalf("AcquireTeardownLock during attached run on Hidden = %v, want nil", err)
	}
	unlock()
	fsm.SyncMonitorLiveness(id, true, true)
	if phase, _ := fsm.Phase(id); phase != daemon.SessionPhaseRecoverable {
		t.Fatalf("SyncMonitorLiveness(recoverable=true) during attached run = %s, want recoverable", phase)
	}
}

func TestClosedAndFailedReopenedChatsResetRuntimeLiveAndNeverStrandAsAlreadyRunning(t *testing.T) {
	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	profileID := h.DefaultProfileID(t)
	ctx := context.Background()

	dir := t.TempDir()
	localChat := &protocol.Session{
		ID:        "reopen-local-chat",
		Label:     "reopen-local-chat",
		Agent:     string(fakeagent.Codex),
		Kind:      protocol.SessionKindChat,
		Directory: dir,
		ProfileID: profileID,
		State:     protocol.SessionStateIdle,
	}
	if err := h.AddSessionWithRuntime(localChat, true, true); err != nil {
		t.Fatal(err)
	}
	if err := h.SetSessionServerLifetime(localChat.ID); err != nil {
		t.Fatalf("SetSessionServerLifetime: %v", err)
	}
	h.SetResumeSessionID(localChat.ID, "reopen-local-conversation")
	if !h.ServerOwns(localChat.ID) {
		t.Fatal("expected local chat with InServer lifetime to report ServerOwns=true")
	}
	if err := h.CloseSession(localChat.ID); err != nil {
		t.Fatalf("CloseSession: %v", err)
	}
	if h.SessionRuntimeLive(localChat.ID) {
		t.Fatal("CloseSession left session_runtime.live = true")
	}

	already, err := h.ReopenSessionRuntime(localChat.ID, dir, profileID)
	if err == nil || already {
		t.Fatalf("first failed ReopenSessionRuntime = (already=%v, err=%v), want (false, error)", already, err)
	}
	if !h.ServerOwns(localChat.ID) {
		t.Fatal("expected reopened local chat to keep ServerOwns=true")
	}
	if phase := h.SessionPhase(ctx, localChat.ID); phase != daemon.SessionPhaseRecoverable {
		t.Fatalf("phase after failed local chat reopen = %s, want recoverable", phase)
	}
	if state := h.SessionState(localChat.ID); state != protocol.SessionStateRecoverable {
		t.Fatalf("stored state after failed local chat reopen = %s, want recoverable", state)
	}
	if h.SessionLive(ctx, localChat.ID) {
		t.Fatal("failed reopened local chat reported SessionLive=true")
	}
	if holds, err := h.ClaimHolds(localChat.ID); err != nil || holds {
		t.Fatalf("failed reopened local chat ClaimHolds = (%v, %v), want (false, nil)", holds, err)
	}

	already2, err2 := h.ReopenSessionRuntime(localChat.ID, dir, profileID)
	if already2 || err2 == nil {
		t.Fatalf("second ReopenSessionRuntime after failed reopen = (already=%v, err=%v), want retry error instead of AlreadyRunning", already2, err2)
	}

	remoteSession := &protocol.Session{
		ID:        "reopen-remote-chat",
		Label:     "reopen-remote-chat",
		Agent:     string(fakeagent.Codex),
		Kind:      protocol.SessionKindChat,
		Host:      protocol.Ptr("offline-outpost"),
		Directory: dir,
		ProfileID: profileID,
		State:     protocol.SessionStateIdle,
	}
	if err := h.AddSessionWithRuntime(remoteSession, true, true); err != nil {
		t.Fatal(err)
	}
	if err := h.SetSessionServerLifetime(remoteSession.ID); err != nil {
		t.Fatalf("SetSessionServerLifetime remote: %v", err)
	}
	if err := h.CloseSession(remoteSession.ID); err != nil {
		t.Fatalf("CloseSession remote: %v", err)
	}
	if h.SessionRuntimeLive(remoteSession.ID) {
		t.Fatal("CloseSession remote left session_runtime.live = true")
	}
	endLaunch, err := h.BeginSessionLaunch(ctx, remoteSession.ID)
	if err != nil {
		t.Fatalf("BeginSessionLaunch remote: %v", err)
	}
	if holds, err := h.ClaimHolds(remoteSession.ID); err != nil || holds {
		t.Fatalf("ClaimHolds during FSM-only Launching = (%v, %v), want (false, nil)", holds, err)
	}
	endLaunch()

	canceledResume := &protocol.Session{
		ID:        "resumed-launch-close-canceled",
		Label:     "resumed-launch-close-canceled",
		Agent:     string(fakeagent.Codex),
		Kind:      protocol.SessionKindChat,
		Directory: dir,
		ProfileID: profileID,
		State:     protocol.SessionStateLaunching,
	}
	if err := h.VerifyCloseCanceledResumedLaunchSkipsStepFailure(canceledResume); err != nil {
		t.Fatal(err)
	}
}

func TestAReopenWithoutItsOwnAdmissionLeavesTheSessionClosed(t *testing.T) {
	h := daemon.NewCheckoutCoordHarness(t, t.TempDir())
	profileID := h.DefaultProfileID(t)
	const session, other = protocol.SessionID("reopen-unadmitted"), protocol.SessionID("reopen-other")
	for _, id := range []protocol.SessionID{session, other} {
		if err := h.AddSessionWithRuntime(&protocol.Session{
			ID: id, Label: string(id), Agent: string(fakeagent.Codex), Kind: protocol.SessionKindTerminal,
			Directory: t.TempDir(), ProfileID: profileID, State: protocol.SessionStateIdle,
		}, true, true); err != nil {
			t.Fatal(err)
		}
		if err := h.CloseSession(id); err != nil {
			t.Fatalf("CloseSession(%s): %v", id, err)
		}
	}

	for proof, reopen := range map[string]func() error{
		"no admission":                func() error { return h.ReopenWithZeroAdmission(session) },
		"another session's admission": func() error { return h.ReopenWithAnotherSessionsAdmission(session, other) },
	} {
		if err := reopen(); err == nil {
			t.Errorf("reopening with %s succeeded, want a refusal", proof)
		}
		if !h.SessionClosed(session) {
			t.Errorf("after reopening with %s the ledger shows %s open, want it still closed", proof, session)
		}
	}
}
