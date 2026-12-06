package main_test

import (
	"encoding/json"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/protocol"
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
