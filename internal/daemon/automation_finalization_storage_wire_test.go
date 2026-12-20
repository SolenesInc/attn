package daemon_test

import (
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestALaunchedAutomationFinishesSavingAfterDatabaseCommitsRecover(t *testing.T) {
	inProcess(t, needsSwitchedFault)
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path("check"), 0755); err != nil {
		t.Fatal(err)
	}
	applyAutomation(t, cli, strings.Replace(manualAutomation(w, "Check the code."), "driver: codex", "driver: claude", 1))
	awaitAutomationChanged(app, 1)
	started := w.PauseAt(pausepoint.AutomationAgentStarted)
	app.Send(protocol.AutomationRunMessage{Cmd: protocol.CmdAutomationRun, DefinitionID: 1, RequestID: "now"})
	started.Await()
	awaitAutomationChanged(app, 1)
	runs := automationRuns(t, cli, 1)
	if len(runs) != 1 || runs[0].State != "pending" {
		t.Fatalf("runs before finalization = %+v, want one pending launch", runs)
	}
	run := runs[0]
	sessionID := protocol.Deref(run.SessionID)
	testworld.AwaitSession(app, string(sessionID), func(s protocol.Session) bool { return s.ID == sessionID })
	restore := w.RefuseDatabaseCommits()
	defer restore()
	started.Release()
	result := testworld.Await(app, protocol.EventAutomationRunResult, automationAnswer[protocol.AutomationRunResultMessage]("now"))
	if result.Success {
		t.Fatalf("run with unavailable persistence = %+v, want the launched run still pending", result)
	}
	runs = automationRuns(t, cli, 1)
	if len(runs) != 1 || runs[0].State != "pending" {
		t.Fatalf("runs after the failed commit = %+v, want the launched run still pending", runs)
	}
	agent := w.Launched(string(sessionID))
	agent.Prompted()
	if err := os.RemoveAll(w.Path("check")); err != nil {
		t.Fatal(err)
	}
	restore()
	setAutomationEnabled(t, cli, 1, false)
	runs = automationRuns(t, cli, 1)
	if len(runs) != 1 || runs[0].ID != run.ID || runs[0].State != "delivered" || protocol.Deref(runs[0].SessionID) != sessionID {
		t.Fatalf("runs after storage recovers = %+v, want the same launched run delivered", runs)
	}
	seed, err := cli.SeedShow("", protocol.Deref(run.SeedID))
	if err != nil || seed.Seed.Status != "growing" {
		t.Fatalf("launched seed = %+v (%v), want its growing state preserved", seed, err)
	}
}

func TestALaunchedAutomationWhoseAgentStoppedIsDeliveredAfterARestartWithoutASecondAgent(t *testing.T) {
	inProcess(t, needsFakeTerminals)
	w := &world{World: prepareWorld(t), terms: testworld.NewTerminals(t)}
	w.start()
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path("check"), 0755); err != nil {
		t.Fatal(err)
	}
	applyAutomation(t, cli, strings.Replace(manualAutomation(w, "Check the code."), "driver: codex", "driver: claude", 1))
	awaitAutomationChanged(app, 1)
	launched := make(chan *testworld.Terminal, 2)
	w.terms.OnNextSpawn(func(term *testworld.Terminal) { launched <- term })
	finalizing := w.PauseAt(pausepoint.AutomationRunFinalizing)
	app.Send(protocol.AutomationRunMessage{Cmd: protocol.CmdAutomationRun, DefinitionID: 1, RequestID: "now"})
	finalizing.Await()
	agent := <-launched
	restore := w.RefuseDatabaseCommits()
	defer restore()
	finalizing.Release()
	testworld.Await(app, protocol.EventAutomationRunResult, automationAnswer[protocol.AutomationRunResultMessage]("now"))
	restore()
	agent.Exit(0)
	w.terms.OnNextSpawn(func(term *testworld.Terminal) { launched <- term })
	w.restart()
	finalizing.Await()
	finalizing.Release()
	app, cli = w.App(), w.Client()
	var runs []protocol.AutomationRunSummary
	for runs = automationRuns(t, cli, 1); runs[0].State == "pending"; runs = automationRuns(t, cli, 1) {
		awaitAutomationChanged(app, 1)
	}
	if runs[0].State != "delivered" {
		t.Fatalf("after the restart the run is %+v, want it delivered", runs[0])
	}
	if len(launched) != 0 {
		t.Fatal("the restart started a second agent for a run whose agent had started")
	}
}
