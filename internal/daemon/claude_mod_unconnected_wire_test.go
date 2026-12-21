package daemon_test

import (
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func claudeAtItsPromptBeforeItsModPolls(t *testing.T, w *world) *bubbleClaude {
	t.Helper()
	w.terms.StartNextClaudeLate()
	app := w.App()
	id := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	booting := len(app.Log())
	agent := w.bootBubbleClaudeWithItsMod(t, id, false)
	if booted := testworld.AwaitSessionSince(app, booting, id, func(s protocol.Session) bool { return s.State != protocol.SessionStateLaunching }); booted.State != protocol.SessionStateIdle {
		t.Fatalf("%s booted %s, want idle", agent.id, booted.State)
	}
	return agent
}

func (a *bubbleClaude) wasGivenNothing(when string) {
	a.t.Helper()
	a.w.settle()
	if given, pasted := a.givenContaining(""), a.term.Pasted(); given != 0 || len(pasted) != 0 {
		a.t.Fatalf("%s the agent was given %q and its terminal was pasted %q, want neither", when, append(a.prompts(), a.term.HeldByMod()...), pasted)
	}
}

func TestARingToAClaudeWhoseModHasNotPolledWaitsAndGoesThroughTheModOnceItPolls(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "peer")
		agent := claudeAtItsPromptBeforeItsModPolls(t, w)

		sent := sendAgentMessage(t, cli, "peer", agent.id, "the schema changed")
		if sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, claudeModNotConnectedDetail) || !strings.Contains(sent.Detail, "Claude Code mod") {
			t.Fatalf("the sender was told %+v, want the message queued for the Claude Code mod", sent)
		}
		agent.wasGivenNothing("before its mod polled")

		agent.term.ClaudeStarted()
		agent.tookDoorbells(1)
		if pasted := agent.term.Pasted(); len(pasted) != 0 {
			t.Fatalf("attn pasted %q into the terminal, want the ring through the mod alone", pasted)
		}
	})
}

func TestAnAnnotationToAClaudeWhoseModHasNotPolledIsRefusedNamingTheModAndNeverTyped(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		agent := claudeAtItsPromptBeforeItsModPolls(t, w)

		if got := submitSessionAnnotationFeedback(w.App(), agent.id, "check the rounding"); got.success || got.status != "error" || !strings.Contains(got.err, "Claude Code mod") {
			t.Fatalf("the annotation was answered %+v, want it refused with a reason that names the Claude Code mod", got)
		}
		agent.wasGivenNothing("before its mod polled")

		agent.term.ClaudeStarted()
		agent.wasGivenNothing("once its mod polled, with the annotation left unsent,")
	})
}

func TestAnAnnotationTheModHeldWhenItWasLostWaitsForTheModAndIsNeverTyped(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session, run := moddedClaude(t, w, app)
	workingOn(t, app, run, session, "write the essay")
	delivered(t, app, session, "check the rounding")
	modEvent(t, run, fakeagent.ModEventHeld, "check the rounding")

	modLost(w, run)
	run.Reply("Done. <!-- attn:state=waiting_input -->")
	nothingElsePrompted(t, app, run, session)
	run.Reply("Noted. <!-- attn:state=waiting_input -->")

	run.ModReload()
	if got := run.Prompted(); got != "check the rounding" || !run.ThroughMod {
		t.Fatalf("once the mod polled again the agent took %q (through the mod: %t), want the held annotation through the mod", got, run.ThroughMod)
	}
}

func TestTheUsersWordsToAClaudeInOvertimeWhoseModIsNotConnectedAreNotTyped(t *testing.T) {
	w, app, cli, session, run := leadAndWorkingClaude(t)
	w.awaitArmed(sessionmonitor.OvertimeTimer)
	w.awaitArmed(claudemod.PollHoldTimer)
	w.advance(sessionmonitor.OvertimeAfter - time.Minute)
	sendAgentMessage(t, cli, "lead", session, "rebase onto main")
	w.awaitArmed(claudemod.PollHoldTimer)
	w.advance(time.Minute)
	modEvent(t, run, fakeagent.ModEventHeld, inboxDoorbell)
	modLost(w, run)

	if got := submitSessionAnnotationFeedback(app, session, "check the rounding"); got.success || !strings.Contains(got.err, claudeModNotConnected) {
		t.Fatalf("the annotation to a run in overtime whose mod is lost was answered %+v, want it refused for %q", got, claudeModNotConnected)
	}
	const words = "Stop before the migration; I am running it myself tonight."
	if asUser := sendPeerMessage(t, cli, "lead", session, words, "as_user"); asUser.Status != protocol.AgentMsgStatusQueued || !strings.Contains(asUser.Detail, claudeModNotConnectedDetail) {
		t.Fatalf("a message as the user to a run in overtime whose mod is lost = %+v, want queued for the mod", asUser)
	}
	nothingElsePrompted(t, app, run, session)
}
