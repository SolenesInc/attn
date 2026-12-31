package daemon_test

import (
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAReloadOrRetryRefusedForAnotherProfilesSessionAnswersTheRequestThatAsked(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	first := w.App()
	session := w.Spawn(first, fakeagent.Claude, w.Path("shop"))
	w.Launched(session)
	second := w.AppOn(string(createProfile(first, "Second").ID))

	reload := uuid.NewString()
	outcome := testworld.Request(second, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 80, Rows: 24, RequestID: &reload},
		protocol.EventCommandOutcome, func(e protocol.CommandOutcomeEvent) bool { return e.RequestID == reload })
	if outcome.Outcome != protocol.CommandOutcomeRefused {
		t.Errorf("the refused reload ended as %+v", outcome)
	}
	result := testworld.Await(second, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
	if result.Success || protocol.Deref(result.Error) == "" {
		t.Errorf("the refused reload answered %+v", result)
	}

	retry := uuid.NewString()
	retried := testworld.Request(second, protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, SessionID: protocol.SessionID(session), RequestID: retry},
		protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == retry })
	if retried.Success || protocol.Deref(retried.Error) == "" {
		t.Errorf("the refused retry answered %+v", retried)
	}
}

func TestAReloadedShellIsShownWithoutTheExitOfItsLastRun(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	session := w.Spawn(app, protocol.AgentShellValue, w.Path("shop"))
	app.TypeLine(session, "exit 42")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return protocol.Deref(s.StateReason) == "process_exited" && s.TerminalExit != nil && s.TerminalExit.Code == 42
	})
	w.settle()

	mark := len(app.Log())
	reloadRespawned(t, app, session)
	for _, frame := range app.Log()[mark:] {
		if strings.Contains(string(frame), `"terminal_exit"`) {
			t.Fatalf("the app was shown the reloaded shell with the exit of its last run: %s", frame)
		}
	}
}

func TestAShellReloadedWhileItsLastRunIsStillEndingIsShownWithoutThatExit(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	session := w.Spawn(app, protocol.AgentShellValue, w.Path("shop"))
	ending := w.PauseAt(pausepoint.PtyExitRuntimeRemoved)
	app.TypeLine(session, "exit 42")
	ending.Await()

	reloadRespawned(t, app, session)
	ending.Release()
	w.settle()

	reloaded := testworld.AwaitSessionFromConnect(w.App(), session, func(protocol.Session) bool { return true })
	if reloaded.TerminalExit != nil || protocol.Deref(reloaded.StateReason) == "process_exited" {
		t.Fatalf("the reloaded shell is shown as %s (%s) with the exit of its last run: %+v", reloaded.State, protocol.Deref(reloaded.StateReason), reloaded.TerminalExit)
	}
}
