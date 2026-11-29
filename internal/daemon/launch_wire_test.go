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

func sendSpawn(t *testing.T, app *testworld.Peer, h fakeagent.Harness, cwd string) string {
	t.Helper()
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(h), Cwd: cwd,
		ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
	})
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

func TestAUserStartedLaunchThatFailsKeepsItsSessionUntilRetry(t *testing.T) {
	w := newWorld(t, fakeagent.Plug)
	app := w.App()
	awaitHarnessOffered(app, "plug")
	allow := w.RefusePlugLaunches("plug could not start: the model provider is unreachable")
	id := sendSpawn(t, app, fakeagent.Plug, w.Path("shop"))
	if result := awaitSpawnResult(app, id); result.Success || !strings.Contains(protocol.Deref(result.Error), "provider is unreachable") {
		t.Fatalf("spawn_result = %+v, want the launch failure", result)
	}
	failed := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.HasPrefix(launchShape(s.Launch), "terminal:failed") && protocol.Deref(s.TurnOwed)
	})
	if failed.State != protocol.SessionStateLaunching || !app.Placed(id) {
		t.Errorf("the failed launch's session is %s, placed %v; want it launching in its pane", failed.State, app.Placed(id))
	}

	allow()
	if retried := retryLaunch(app, id); !retried.Success {
		t.Fatalf("retry_launch = %+v, want the launch to start its terminal", retried)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil && !protocol.Deref(s.TurnOwed) })
	w.Launched(id)

	if again := retryLaunch(app, id); again.Success || !strings.Contains(protocol.Deref(again.Error), "has no launch") {
		t.Errorf("retry_launch on a session whose terminal runs = %+v, want a refusal", again)
	}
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

func TestAnAttnStartedLaunchThatFailsIsDiscarded(t *testing.T) {
	w := newWorld(t, fakeagent.Plug)
	app := w.App()
	awaitHarnessOffered(app, "plug")
	defer w.RefusePlugLaunches("plug could not start: the model provider is unreachable")()
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	request := brief(cwd, "Investigate the tracked task.")
	request.Agent = protocol.Ptr(string(fakeagent.Plug))
	if _, err := w.Client().Delegate(request); err == nil || !strings.Contains(err.Error(), "provider is unreachable") {
		t.Fatalf("delegating to a plug that cannot start: %v, want the launch failure", err)
	}
	registered := testworld.Await(app, protocol.EventSessionRegistered, func(m protocol.SessionRegisteredMessage) bool { return m.Session.Launch != nil })
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return m.Session.ID == registered.Session.ID })
	for _, session := range w.App().Initial.Sessions {
		if session.ID == registered.Session.ID {
			t.Errorf("the delegation that could not start is still listed: %+v", session)
		}
	}
}

func TestAFailedServerLifetimeLaunchIsNotRevivedOrReloadedWithoutRetry(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	missing := w.Path("missing-shop")
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(fakeagent.Codex), Cwd: missing,
		ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
	})
	if result := awaitSpawnResult(app, id); result.Success {
		t.Fatalf("spawn_result = %+v, want the missing-directory failure", result)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.Contains(launchShape(s.Launch), "terminal:failed(") && protocol.Deref(s.TurnOwed)
	})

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

	if retried := retryLaunch(app, id); !retried.Success {
		t.Fatalf("retry_launch = %+v, want the Codex session started", retried)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil && !protocol.Deref(s.TurnOwed) })
	w.Launched(id)
}
