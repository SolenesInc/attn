package daemon_test

import (
	"encoding/json"
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func sendSpawn(t *testing.T, app *testworld.Peer, h fakeagent.Harness, cwd string, opts ...func(*protocol.SpawnSessionMessage)) string {
	t.Helper()
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	msg := protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(h), Cwd: cwd,
		ProfileID: protocol.ProfileID(app.SelectedProfile()), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
	}
	for _, opt := range opts {
		opt(&msg)
	}
	app.Send(msg)
	return id
}

func awaitSpawnResult(app *testworld.Peer, id string) protocol.SpawnResultMessage {
	app.T.Helper()
	return testworld.Await(app, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return string(r.ID) == id })
}

func launchShape(launch *protocol.SessionLaunch) string {
	if launch == nil {
		return "none"
	}
	parts := make([]string, 0, len(launch.Steps))
	for _, step := range launch.Steps {
		part := string(step.Kind) + ":" + string(step.State)
		if step.Error != nil {
			part += "(" + *step.Error + ")"
		}
		parts = append(parts, part)
	}
	return strings.Join(parts, " ")
}

func retryLaunch(app *testworld.Peer, id string) protocol.RetryLaunchResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id)},
		protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == requestID })
}

func retryLaunchSettlingItsTurn(app *testworld.Peer, beforeItsAgentStarts *testworld.Pause, id string) protocol.RetryLaunchResultMessage {
	app.T.Helper()
	mark := len(app.Log())
	requestID := uuid.NewString()
	app.Send(protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id)})
	beforeItsAgentStarts.Await()
	testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
		return strings.Contains(launchShape(s.Launch), ":running") && !protocol.Deref(s.TurnOwed)
	})
	beforeItsAgentStarts.Release()
	return testworld.Await(app, protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == requestID })
}

func TestALaunchTileSessionIsPlacedWithItsStepsBeforeItsTerminalStarts(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	held := w.PauseAt(pausepoint.LaunchStepRunning)
	id := sendSpawn(t, app, fakeagent.Claude, w.Path("shop"))
	held.Await()

	placed := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return launchShape(s.Launch) == "harness:running terminal:pending"
	})
	if !app.Placed(id) {
		t.Errorf("the launching session has no pane while its harness step runs, want it placed before its steps")
	}
	if placed.State != protocol.SessionStateLaunching {
		t.Errorf("the session is %s while its launch runs, want launching", placed.State)
	}
	labels := []string{placed.Launch.Steps[0].Label, placed.Launch.Steps[1].Label}
	if labels[0] != "Check Claude Code" || labels[1] != "Start Claude Code" {
		t.Errorf("step labels = %q, want the harness check and the start, named for Claude Code", labels)
	}
	if placed.Launch.Steps[0].StartedAt == nil {
		t.Errorf("the running harness step has no started_at")
	}

	held.Release()
	if result := awaitSpawnResult(app, id); !result.Success {
		t.Fatalf("spawn_result = %+v, want success once the terminal starts", result)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil })
	w.Launched(id)
}

func TestEveryClientHearsOfANewSessionBeforeThePaneThatShowsIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	requester := w.App()
	observer := w.App()
	id := w.Spawn(requester, shellHarness, w.Path("shell"))
	testworld.Await(observer, protocol.EventProfileArrangementChanged, func(e protocol.ProfileArrangementChangedMessage) bool {
		return paneShowing(e.Desktops, id) != nil
	})
	for name, peer := range map[string]*testworld.Peer{"the requester": requester, "an observer": observer} {
		if got, want := newSessionEvents(peer.Log(), id), []string{protocol.EventSessionRegistered, protocol.EventProfileArrangementChanged}; !slices.Equal(got, want) {
			t.Errorf("%s heard the new shell as %v, want %v, its launch known before its pane shows", name, got, want)
		}
	}
}

// newSessionEvents lists, in order, the first registration of id carrying its launch and the
// first arrangement showing its pane.
func newSessionEvents(log []json.RawMessage, id string) []string {
	var heard []string
	for _, raw := range log {
		var e struct {
			Event    string             `json:"event"`
			Session  *protocol.Session  `json:"session"`
			Desktops []protocol.Desktop `json:"desktops"`
		}
		if json.Unmarshal(raw, &e) != nil {
			continue
		}
		var step bool
		switch e.Event {
		case protocol.EventSessionRegistered:
			step = e.Session != nil && string(e.Session.ID) == id && e.Session.Launch != nil
		case protocol.EventProfileArrangementChanged:
			step = paneShowing(e.Desktops, id) != nil
		}
		if step && !slices.Contains(heard, e.Event) {
			heard = append(heard, e.Event)
		}
	}
	return heard
}

func TestRetryLaunchIsRefusedWhileTheLaunchRuns(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	held := w.PauseAt(pausepoint.LaunchStepRunning)
	id := sendSpawn(t, app, fakeagent.Claude, w.Path("shop"))
	held.Await()
	if retried := retryLaunch(app, id); retried.Success || !strings.Contains(protocol.Deref(retried.Error), "has not failed") {
		t.Errorf("retry_launch on a running launch = %+v, want a refusal saying it has not failed", retried)
	}
	held.Release()
	awaitSpawnResult(app, id)
}

func TestClosingAnUnfinishedLaunchLeavesNoSessionAndNoLedgerRow(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	held := w.PauseAt(pausepoint.LaunchStepRunning)
	closing := w.PauseAt(pausepoint.LaunchCloseWaiting)
	id := sendSpawn(t, app, fakeagent.Claude, w.Path("shop"))
	held.Await()
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch != nil })

	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(id)})
	closing.Await()
	closing.Release()
	held.Release()
	if closed := testworld.Await(app, protocol.EventSessionCloseResult, func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == id }); !closed.Accepted {
		t.Fatalf("closing the launching session = %+v, want it accepted", closed)
	}
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == id })
	awaitSpawnResult(app, id)
	if app.Placed(id) {
		t.Errorf("the closed launch still has a pane")
	}
	if shown, err := w.Client().SessionShow(protocol.SessionID(id)); err == nil {
		t.Errorf("the closed launch left a ledger row: %+v", shown)
	}
}

func TestAFailedServerLifetimeLaunchKeepsItsSessionAndIsNotRevivedOrReloadedWithoutRetry(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	missing := w.Path("missing-shop")
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(fakeagent.Codex), Cwd: missing,
		ProfileID: protocol.ProfileID(app.SelectedProfile()), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
	})
	if result := awaitSpawnResult(app, id); result.Success {
		t.Fatalf("spawn_result = %+v, want the missing-directory failure", result)
	}
	failed := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.Contains(launchShape(s.Launch), "terminal:failed(") && protocol.Deref(s.TurnOwed)
	})
	if failed.State != protocol.SessionStateLaunching || !app.Placed(id) {
		t.Errorf("the failed launch's session is %s, placed %v; want it launching in its pane", failed.State, app.Placed(id))
	}

	if err := os.MkdirAll(missing, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(missing, "trusted")
	reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(id), Cols: 100, Rows: 30},
		protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == id })
	if reloaded.Success {
		t.Fatalf("reload_session on a failed launch succeeded, want refusal")
	}
	terminal := app.Terminal(id)
	revived := testworld.Request(app, protocol.AttachSessionMessage{
		Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal),
		AttachPolicy: protocol.Ptr(protocol.AttachPolicyRevive), Cols: protocol.Ptr(100), Rows: protocol.Ptr(30),
	}, protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return string(r.ID) == terminal })
	if revived.Success {
		t.Fatalf("attach_session with revive on a failed launch succeeded, want refusal")
	}

	w.restart()
	app = w.App()
	restarted := testworld.AwaitSessionFromConnect(app, id, func(s protocol.Session) bool {
		return s.Launch != nil
	})
	if !strings.Contains(launchShape(restarted.Launch), "terminal:failed(") || !protocol.Deref(restarted.TurnOwed) {
		t.Fatalf("after restart, the failed Codex launch is %s (turn_owed=%v), want it still failed and waiting for retry", launchShape(restarted.Launch), protocol.Deref(restarted.TurnOwed))
	}

	if retried := retryLaunchSettlingItsTurn(app, w.PauseAt(pausepoint.LaunchStepRunning), id); !retried.Success {
		t.Fatalf("retry_launch = %+v, want the Codex session started", retried)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil })
	w.Launched(id)

	if again := retryLaunch(app, id); again.Success || !strings.Contains(protocol.Deref(again.Error), "has no launch") {
		t.Errorf("retry_launch on a session whose terminal runs = %+v, want a refusal", again)
	}
}

func TestALaunchingChatIsNotLiveAndClosingItMidActivationStopsItsAgent(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	registerSessions(t, w, cli, "lead")

	held := w.PauseAt(pausepoint.LaunchStepRunning)
	launching := sendSpawn(t, app, fakeagent.Codex, w.Path("chat-launching"), inChat)
	held.Await()
	testworld.AwaitSession(app, launching, func(s protocol.Session) bool { return s.Launch != nil })

	shown, err := cli.SessionShow(protocol.SessionID(launching))
	if err != nil {
		t.Fatalf("session show launching chat %s: %v", launching, err)
	}
	if verdict := shown.Reopen; verdict == nil || verdict.Reopenable || !strings.Contains(protocol.Deref(verdict.Reason), "launching") {
		t.Fatalf("reopen verdict on launching chat = %+v, want launching refusal (not live)", verdict)
	}
	sent := sendAgentMessage(t, cli, "lead", launching, "Wait until the chat finishes launching.")
	if !strings.Contains(sent.Detail, "launching") {
		t.Fatalf("messaging a launching chat answered %q, want a queued-while-launching detail", sent.Detail)
	}

	held.Release()
	if result := awaitSpawnResult(app, launching); !result.Success {
		t.Fatalf("launching chat spawn_result = %+v, want success", result)
	}
	testworld.AwaitSession(app, launching, func(s protocol.Session) bool { return s.Launch == nil })
	if got := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, "Wait until the chat finishes launching.") && !strings.Contains(got, "inbox") {
		t.Fatalf("after launch finished, the chat received %q, want the queued message", got)
	}
	testworld.AwaitSession(app, launching, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	failed := sendSpawn(t, app, fakeagent.Codex, w.Path("chat-failed-not-git"), inChat, func(m *protocol.SpawnSessionMessage) {
		m.Worktree = &protocol.LaunchWorktree{Branch: "feat/missing", Existing: protocol.Ptr(true)}
	})
	if result := awaitSpawnResult(app, failed); result.Success {
		t.Fatalf("failed chat launch spawn_result = %+v, want worktree failure", result)
	}
	testworld.AwaitSession(app, failed, func(s protocol.Session) bool { return s.Launch != nil })
	if reopened := reopenOverTheWebSocket(app, failed); reopened.Success || !strings.Contains(protocol.Deref(reopened.Error), "launching") {
		t.Fatalf("reopening a failed chat launch = %+v, want launching refusal", reopened)
	}

	activating := w.PauseAt(pausepoint.AgentLaunchActivating)
	closing := w.PauseAt(pausepoint.LaunchCloseWaiting)
	cancelled := sendSpawn(t, app, fakeagent.Codex, w.Path("chat-cancelled"), inChat, func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr("hello before cancel")
	})
	activating.Await()
	w.AwaitACPRead(acpPrompt)

	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(cancelled)})
	closing.Await()
	closing.Release()
	activating.Release()

	w.AwaitACPRead(fakeagent.ACPStopped)
	if closed := testworld.Await(app, protocol.EventSessionCloseResult, func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == cancelled }); !closed.Accepted {
		t.Fatalf("closing the activating chat = %+v, want accepted", closed)
	}
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == cancelled })
	awaitSpawnResult(app, cancelled)
	if app.Placed(cancelled) {
		t.Errorf("the cancelled chat launch still has a pane")
	}
	if shown, err := cli.SessionShow(protocol.SessionID(cancelled)); err == nil {
		t.Errorf("the cancelled chat launch left a ledger row: %+v", shown)
	}
}
