//go:build realclaude

package main_test

import (
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/testworld"
)

func sessionUpdates(t *testing.T, app *testworld.Peer, from, to int, id string) []protocol.Session {
	t.Helper()
	var updates []protocol.Session
	for _, raw := range app.Log()[from:to] {
		var carrier struct {
			Session  *protocol.Session  `json:"session"`
			Sessions []protocol.Session `json:"sessions"`
		}
		if err := json.Unmarshal(raw, &carrier); err != nil {
			continue
		}
		if carrier.Session != nil {
			carrier.Sessions = append(carrier.Sessions, *carrier.Session)
		}
		for _, s := range carrier.Sessions {
			if s.ID == protocol.SessionID(id) {
				updates = append(updates, s)
			}
		}
	}
	return updates
}

func stopsJudged(t *testing.T, s *testworld.Stack, session string) []string {
	t.Helper()
	var explained protocol.StateExplainResult
	s.Attn("state", "explain", session, "--json").JSON(t, &explained)
	var judged []string
	for _, observation := range explained.Observations {
		if observation.Source == string(sessionstate.SourceClassifier) {
			judged = append(judged, observation.ObservedAt+" "+observation.Claim+" "+protocol.Deref(observation.Detail))
		}
	}
	return judged
}

func TestRealClaudeStaysWorkingWhileItsGoalRefusesTheStopAndSettlesOnceTheGoalIsMet(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, work := realClaudeThatRunsBash(t)

	const condition = "the totals are checked"
	beforeTheFirstCheck := makeFifo(t, filepath.Join(work, "before-the-first-check.fifo"))
	afterTheFirstCheck := makeFifo(t, filepath.Join(work, "after-the-first-check.fifo"))
	afterTheSecondCheck := makeFifo(t, filepath.Join(work, "after-the-second-check.fifo"))
	model.RunBashAfter(condition, "cat "+beforeTheFirstCheck)
	model.RunBashAfter(fakeclaudeapi.GoalUnmetReason, "cat "+afterTheFirstCheck)
	model.RunBashAfter(fakeclaudeapi.GoalUnmetReason, "cat "+afterTheSecondCheck)

	working := func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking }
	goalSet := len(app.Log())
	typedByAnAgent(app, recipient, "/goal "+condition)
	tool := toolReading(t, beforeTheFirstCheck)
	defer tool.Close()
	testworld.AwaitSessionSince(app, goalSet, recipient, working)
	goalRunning := len(app.Log())

	for _, afterARefusedCheck := range []string{afterTheFirstCheck, afterTheSecondCheck} {
		if err := tool.Close(); err != nil {
			t.Fatal(err)
		}
		tool = toolReading(t, afterARefusedCheck)
		defer tool.Close()
	}

	twoChecksRefused := len(app.Log())
	model.MeetGoal()
	if err := tool.Close(); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSessionSince(app, twoChecksRefused, recipient, notWorking)

	for _, update := range sessionUpdates(t, app, goalRunning, twoChecksRefused, recipient) {
		if !working(update) {
			t.Errorf("the session went %s (%s) while its goal refused the stop, want it working until the goal is met", update.State, protocol.Deref(update.StateReason))
		}
	}
	if judged := stopsJudged(t, s, recipient); len(judged) != 1 {
		t.Errorf("attn judged %d stops of a turn whose goal refused two, want one, the stop that met the goal: %q", len(judged), judged)
	}
}

func notWorking(s protocol.Session) bool { return s.State != protocol.SessionStateWorking }

// aTurnThatStops has Claude take a prompt, run a tool and stop, and returns once the session left working.
func aTurnThatStops(t *testing.T, app *testworld.Peer, model *fakeclaudeapi.Model, session, work string) protocol.Session {
	t.Helper()
	const asked = "check the totals"
	held := makeFifo(t, filepath.Join(work, "tool.fifo"))
	model.RunBashAfter(asked, "cat "+held)
	typedByAnAgent(app, session, asked)
	tool := toolReading(t, held)
	defer tool.Close()
	toolRunning := len(app.Log())
	if err := tool.Close(); err != nil {
		t.Fatal(err)
	}
	return testworld.AwaitSessionSince(app, toolRunning, session, notWorking)
}

func TestRealClaudeThatStopsSettlesAndItsStopIsJudgedOnce(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, work := realClaudeThatRunsBash(t)
	aTurnThatStops(t, app, model, recipient, work)
	if judged := stopsJudged(t, s, recipient); len(judged) != 1 {
		t.Errorf("attn judged %d stops of a turn that stopped once, want one: %q", len(judged), judged)
	}
}

func TestRealClaudeLaunchedWithTheCommandStopHookHasItsStopJudgedOnce(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, work := realClaudeThatRunsBashLaunched(t, true)
	aTurnThatStops(t, app, model, recipient, work)
	if judged := stopsJudged(t, s, recipient); len(judged) != 1 {
		t.Errorf("attn judged %d stops of a turn that stopped once, want one, from the command hook: %q", len(judged), judged)
	}
}

func TestRealClaudeWhoseGoalRefusesEveryStopSettlesOnceClaudeStopsAsking(t *testing.T) {
	t.Parallel()
	s, app, _, recipient, _ := realClaudeThatRunsBash(t)
	goalSet := len(app.Log())
	typedByAnAgent(app, recipient, "/goal the totals are checked")
	goalRunning := testworld.AwaitSessionSince(app, goalSet, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	testworld.AwaitStateAfter(app, goalRunning, notWorking)
	if judged := stopsJudged(t, s, recipient); len(judged) != 1 {
		t.Errorf("attn judged %d stops of a turn whose goal refused every stop, want one, when the turn ended: %q", len(judged), judged)
	}
}

func TestEscWhileRealClaudesGoalKeepsTheTurnGoingEndsTheTurnWithNoStopJudged(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, work := realClaudeThatRunsBash(t)
	const condition = "the totals are checked"
	beforeTheCheck := makeFifo(t, filepath.Join(work, "before-the-check.fifo"))
	afterTheCheck := makeFifo(t, filepath.Join(work, "after-the-check.fifo"))
	model.RunBashAfter(condition, "cat "+beforeTheCheck)
	model.RunBashAfter(fakeclaudeapi.GoalUnmetReason, "cat "+afterTheCheck)
	typedByAnAgent(app, recipient, "/goal "+condition)
	tool := toolReading(t, beforeTheCheck)
	defer tool.Close()
	if err := tool.Close(); err != nil {
		t.Fatal(err)
	}
	tool = toolReading(t, afterTheCheck)
	defer tool.Close()

	pressed := len(app.Log())
	stopReadingTranscripts := s.FireTimers(sessionmonitor.TranscriptPoll)
	s.FirePending(sessionmonitor.TranscriptPoll)
	app.Type(recipient, "\x1b", "agent")
	testworld.AwaitSessionSince(app, pressed, recipient, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.StateReason) == string(sessionstate.ReasonTurnAborted)
	})
	stopReadingTranscripts()

	const next = "carry on with the receipts"
	mark, asked := model.Mark(), len(app.Log())
	typedByAnAgent(app, recipient, next)
	model.AwaitPromptSince(t, mark, next)
	testworld.AwaitStateAfter(app, testworld.AwaitSessionSince(app, asked, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking }), notWorking)
	if judged := stopsJudged(t, s, recipient); len(judged) != 1 {
		t.Errorf("attn judged %d stops once the turn after Esc stopped, want that turn's one and none of the turn Esc ended: %q", len(judged), judged)
	}
}

func TestRealClaudeThatStopsWithAShellInTheBackgroundStaysWorkingUntilTheTurnAfterTheShellStops(t *testing.T) {
	t.Parallel()
	_, app, model, recipient, work := realClaudeThatRunsBash(t)
	const asked = "start the deploy"
	deploy := makeFifo(t, filepath.Join(work, "deploy.fifo"))
	model.RunBackgroundBashAfter(asked, "cat "+deploy)
	asking := len(app.Log())
	typedByAnAgent(app, recipient, asked)
	shell := toolReading(t, deploy)
	defer shell.Close()
	app.AwaitScreen(recipient, "1 shell still running")
	shellRunning := len(app.Log())
	if err := shell.Close(); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSessionSince(app, shellRunning, recipient, notWorking)
	turnRunning := false
	for _, update := range sessionUpdates(t, app, asking, shellRunning, recipient) {
		turnRunning = turnRunning || !notWorking(update)
		if turnRunning && notWorking(update) {
			t.Errorf("the session went %s (%s) while the shell Claude left ran, want it working until the shell's turn stops", update.State, protocol.Deref(update.StateReason))
		}
	}
}

func TestRealClaudeThatAsksWithAShellRunningWaitsForTheUserAndTakesMailWhileTheShellRuns(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, work := realClaudeThatRunsBash(t)
	const reviewer = "rev-1111-2222"
	register(t, s, reviewer, "reviewer")
	const asked = "start the deploy"
	deploy := makeFifo(t, filepath.Join(work, "deploy.fifo"))
	model.RunBackgroundBashAfter(asked, "cat "+deploy)
	model.Script([]fakeclaudeapi.Rule{{
		When:  fakeclaudeapi.When{Prompt: "running in background"},
		Reply: fakeclaudeapi.Reply{Text: "The deploy is running. Which region is next? <!-- attn:state=waiting_input -->"},
	}})
	asking := len(app.Log())
	typedByAnAgent(app, recipient, asked)
	shell := toolReading(t, deploy)
	defer shell.Close()
	app.AwaitScreen(recipient, "1 shell still running")
	testworld.AwaitSessionSince(app, asking, recipient, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.StateReason) == string(sessionstate.ReasonClassifierVerdict)
	})

	mark := model.Mark()
	if sent := s.Run(testworld.Invocation{Args: []string{"agent", "msg", recipient, "the discount is applied after tax"}, Session: reviewer}); sent.Code != 0 {
		t.Fatalf("attn agent msg exited %d: %s%s", sent.Code, sent.Stdout, sent.Stderr)
	}
	model.AwaitPromptSince(t, mark, "unread items in your attn inbox")
}

func TestAnAPIErrorAfterRealClaudesGoalRefusedAStopKeepsShowingTheErrorUntilTheNextPrompt(t *testing.T) {
	t.Parallel()
	_, app, model, recipient, work := realClaudeThatRunsBash(t)
	const condition = "the totals are checked"
	beforeTheCheck := makeFifo(t, filepath.Join(work, "before-the-check.fifo"))
	model.RunBashAfter(condition, "cat "+beforeTheCheck)
	model.RefuseAfter(fakeclaudeapi.GoalUnmetReason)
	typedByAnAgent(app, recipient, "/goal "+condition)
	tool := toolReading(t, beforeTheCheck)
	defer tool.Close()
	toolRunning := len(app.Log())
	if err := tool.Close(); err != nil {
		t.Fatal(err)
	}
	failed := testworld.AwaitSessionSince(app, toolRunning, recipient, notWorking)
	if reason := protocol.Deref(failed.StateReason); failed.State != protocol.SessionStateWaitingInput || !strings.Contains(reason, "program_error") {
		t.Errorf("after the API refused the request the session is %s (%s), want it waiting on the error", failed.State, reason)
	}

	model.RefuseAfter("")
	model.MeetGoal()
	const next = "carry on with the receipts"
	mark, asked := model.Mark(), len(app.Log())
	typedByAnAgent(app, recipient, next)
	model.AwaitPromptSince(t, mark, next)
	testworld.AwaitStateAfter(app, testworld.AwaitSessionSince(app, asked, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking }), notWorking)
	for _, update := range sessionUpdates(t, app, toolRunning, asked, recipient) {
		if reason := protocol.Deref(update.StateReason); notWorking(update) && !strings.Contains(reason, "program_error") {
			t.Errorf("before the next prompt the session went %s (%s), want it to keep showing the API error", update.State, reason)
		}
	}
}

func TestAnOutpostClaudesStopReachesTheHomeFromItsMod(t *testing.T) {
	m := newOutpostMod(t)
	app := m.pair.App
	turnRunning := m.workingOn(t, app, "deploy to staging")
	m.run.Reply("Deployed.")
	testworld.AwaitStateAfter(app, turnRunning, notWorking)
}
