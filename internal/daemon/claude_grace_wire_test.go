package daemon_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

const usersWordsGrace = 5 * time.Minute

func typedIntoTheRunningTurn(t *testing.T, run *fakeagent.Run, words string) {
	t.Helper()
	if got := run.Prompted(); got != words || run.ThroughMod {
		t.Fatalf("the agent took %q (through the mod: %t), want %q typed into the running turn", got, run.ThroughMod, words)
	}
}

func TestTheUsersWordsAClaudeTurnHoldsAreTypedOnceItRunsFiveMinutesAndAnAgentsMessageStillWaitsForTwenty(t *testing.T) {
	w, app, cli, session, run := leadAndWorkingClaude(t)
	w.awaitArmed(claudemod.GraceTimer)
	delivered(t, app, session, "check the rounding")
	modEvent(t, run, fakeagent.ModEventHeld, "check the rounding")
	if sent := sendAgentMessage(t, cli, "lead", session, "rebase onto main"); sent.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a message to a turn under 5 minutes = %+v, want queued for the turn's end", sent)
	}

	advanceWhileTheModPolls(w, usersWordsGrace-time.Minute)
	nothingElsePrompted(t, app, run, session)
	advanceWhileTheModPolls(w, time.Minute)
	typedIntoTheRunningTurn(t, run, "check the rounding")

	delivered(t, app, session, "then the totals")
	typedIntoTheRunningTurn(t, run, "then the totals")
	if appended := run.ModToolBoundary(); len(appended) != 0 {
		t.Fatalf("at a tool call after 5 minutes the turn took %q, want the agent's message to wait for 20", appended)
	}

	advanceWhileTheModPolls(w, sessionmonitor.OvertimeAfter-usersWordsGrace)
	modEvent(t, run, fakeagent.ModEventHeld, inboxDoorbell)
	oneDoorbellAtTheNextToolCall(t, run)
	readInbox(t, cli, session, 0)

	before := shownNow(app, session)
	run.Reply("Rebased. <!-- attn:state=idle -->")
	testworld.AwaitSessionSince(app, before.log, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	workingOn(t, app, run, session, "now write the changelog")
	delivered(t, app, session, "and the footnotes")
	modEvent(t, run, fakeagent.ModEventHeld, "and the footnotes")
	advanceWhileTheModPolls(w, usersWordsGrace-time.Minute)
	nothingElsePrompted(t, app, run, session)
}

func TestAClaudeTurnThatEndsWithinFiveMinutesTakesTheUsersWordsThroughItsModAndTheNextTurnCountsFromItsOwnStart(t *testing.T) {
	w, app, _, session, run := leadAndWorkingClaude(t)
	delivered(t, app, session, "check the rounding")
	modEvent(t, run, fakeagent.ModEventHeld, "check the rounding")
	advanceWhileTheModPolls(w, usersWordsGrace-time.Minute)

	submittedAtTurnEnd(t, run, "check the rounding", true)
	delivered(t, app, session, "then the totals")
	modEvent(t, run, fakeagent.ModEventHeld, "then the totals")
	advanceWhileTheModPolls(w, usersWordsGrace-time.Minute)
	nothingElsePrompted(t, app, run, session)

	advanceWhileTheModPolls(w, time.Minute)
	typedIntoTheRunningTurn(t, run, "then the totals")
}

func TestAPermissionQuestionOpenWhenAClaudeTurnPassesFiveMinutesHoldsTheUsersWordsUntilItIsAnswered(t *testing.T) {
	w, app, _, session, run := leadAndWorkingClaude(t)
	delivered(t, app, session, "check the rounding")
	modEvent(t, run, fakeagent.ModEventHeld, "check the rounding")
	permissionQuestion(t, w, app, session)
	waits := w.PauseAt(pausepoint.ClaudeModReturnWaits)

	advanceWhileTheModPolls(w, usersWordsGrace)
	waits.Await()
	waits.Release()

	if err := w.Client().UpdateState(protocol.TerminalID(w.Terminal(session)), protocol.StateWorking); err != nil {
		t.Fatalf("answer the permission question: %v", err)
	}
	typedIntoTheRunningTurn(t, run, "check the rounding")
}

func TestTheUsersWordsToAClaudeTurnWhoseModIsLostAreNotTypedWhenItPassesFiveMinutes(t *testing.T) {
	w, app, _, session, run := leadAndWorkingClaude(t)
	delivered(t, app, session, "check the rounding")
	modEvent(t, run, fakeagent.ModEventHeld, "check the rounding")

	modLost(w, run)
	w.advance(usersWordsGrace)
	nothingElsePrompted(t, app, run, session)
}
