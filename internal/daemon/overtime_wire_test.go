package daemon_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

const overtimeReceipt = "takes the message at its next step, because its run is in overtime"

func oneDoorbellAtTheNextToolCall(t *testing.T, run *fakeagent.Run) {
	t.Helper()
	appended := run.ModToolBoundary()
	if len(appended) != 1 || !strings.Contains(appended[0], inboxDoorbell) || strings.Contains(appended[0], "rebase") || strings.Contains(appended[0], "linter") {
		t.Fatalf("at the next tool call the mod appended %q, want one inbox doorbell and no message body", appended)
	}
}

func explainedOvertime(t *testing.T, cli *client.Client, session string) *protocol.StateExplainEntry {
	t.Helper()
	var explained protocol.StateExplainResult
	if err := cli.RunCommand("state explain", "", map[string]any{"id": session}, &explained); err != nil {
		t.Fatalf("state explain %s: %v", session, err)
	}
	for _, observation := range explained.Observations {
		if observation.Claim == "overtime" {
			return &observation
		}
	}
	return nil
}

func TestAClaudeRunPastTwentyMinutesTakesItsMailAtTheNextToolCallAndTheUsersWordsTyped(t *testing.T) {
	w, app, cli, session, run := leadAndWorkingClaude(t)
	w.awaitArmed(sessionmonitor.OvertimeTimer)
	w.awaitArmed(claudemod.PollHoldTimer)
	w.advance(sessionmonitor.OvertimeAfter - time.Minute)

	early := sendAgentMessage(t, cli, "lead", session, "rebase onto main")
	if early.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a message to a run under 20 minutes = %+v, want queued for the turn's end", early)
	}
	if observed := explainedOvertime(t, cli, session); observed != nil {
		t.Fatalf("state explain names overtime for a run under 20 minutes: %+v", observed)
	}
	w.awaitArmed(claudemod.PollHoldTimer)
	w.advance(time.Minute)

	modEvent(t, run, fakeagent.ModEventHeld, inboxDoorbell)
	oneDoorbellAtTheNextToolCall(t, run)
	if got := inboxContents(readInbox(t, cli, session, 0).Items); got != "rebase onto main" {
		t.Fatalf("the agent read %q from its inbox mid-turn, want the queued message", got)
	}
	if observed := explainedOvertime(t, cli, session); observed == nil || protocol.Deref(observed.Cause) != sessionmonitor.OvertimeRanLong {
		t.Fatalf("state explain shows %+v, want overtime because the run ran long", observed)
	}

	late := sendAgentMessage(t, cli, "lead", session, "and run the linter")
	if late.Status != protocol.AgentMsgStatusNotified || !strings.Contains(late.Detail, overtimeReceipt) {
		t.Fatalf("a message to a run in overtime = %+v, want notified with %q", late, overtimeReceipt)
	}
	modEvent(t, run, fakeagent.ModEventHeld, inboxDoorbell)
	oneDoorbellAtTheNextToolCall(t, run)

	delivered(t, app, session, "check the rounding")
	if got := run.Prompted(); got != "check the rounding" || run.ThroughMod {
		t.Fatalf("the agent took %q (through the mod: %t), want the annotation typed into the running turn", got, run.ThroughMod)
	}
	const words = "Stop before the migration; I am running it myself tonight."
	asUser := sendPeerMessage(t, cli, "lead", session, words, "as_user")
	if asUser.Status != protocol.AgentMsgStatusNotified || !strings.Contains(asUser.Detail, overtimeReceipt) {
		t.Fatalf("a message as the user to a run in overtime = %+v, want notified with %q", asUser, overtimeReceipt)
	}
	if got := run.Prompted(); got != words || run.ThroughMod {
		t.Fatalf("the agent took %q (through the mod: %t), want the user's words typed into the running turn", got, run.ThroughMod)
	}
}

func TestOvertimeEndsWithItsRunSoTheNextRunKeepsItsMailForTheTurnsEnd(t *testing.T) {
	for _, tc := range []struct {
		name   string
		endRun func(t *testing.T, w *world, app *testworld.Peer, run *fakeagent.Run, session string) *fakeagent.Run
	}{
		{"the agent stops", func(t *testing.T, _ *world, app *testworld.Peer, run *fakeagent.Run, session string) *fakeagent.Run {
			before := shownNow(app, session)
			run.Reply("Rebased. <!-- attn:state=idle -->")
			testworld.AwaitSessionSince(app, before.log, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			return run
		}},
		{"the agent asks the user", func(t *testing.T, _ *world, app *testworld.Peer, run *fakeagent.Run, session string) *fakeagent.Run {
			before := shownNow(app, session)
			run.Reply("Rebase onto main or onto release? <!-- attn:state=waiting_input -->")
			testworld.AwaitSessionSince(app, before.log, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
			return run
		}},
		{"the user presses Esc", func(t *testing.T, _ *world, app *testworld.Peer, run *fakeagent.Run, session string) *fakeagent.Run {
			stoppedByEsc(t, app, run, session)
			return run
		}},
		{"the session closes and reopens", func(t *testing.T, w *world, app *testworld.Peer, _ *fakeagent.Run, session string) *fakeagent.Run {
			closePane(app, sessionPane{session: session})
			if reopened := reopenOverTheWebSocket(app, session); !reopened.Success {
				t.Fatalf("reopen %s: %s", session, protocol.Deref(reopened.Error))
			}
			reopened := w.Launched(session)
			w.awaitTimer(claudemod.PollHoldTimer)
			return reopened
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w, app, cli, session, run := leadAndWorkingClaude(t)
			w.awaitArmed(sessionmonitor.OvertimeTimer)
			w.awaitArmed(claudemod.PollHoldTimer)
			w.advance(sessionmonitor.OvertimeAfter)
			if sent := sendAgentMessage(t, cli, "lead", session, "rebase onto main"); !strings.Contains(sent.Detail, overtimeReceipt) {
				t.Fatalf("a message to a run in overtime = %+v, want %q", sent, overtimeReceipt)
			}
			modEvent(t, run, fakeagent.ModEventHeld, inboxDoorbell)
			oneDoorbellAtTheNextToolCall(t, run)
			readInbox(t, cli, session, 0)

			run = tc.endRun(t, w, app, run, session)
			workingOn(t, app, run, session, "now write the changelog")
			sent := sendAgentMessage(t, cli, "lead", session, "and run the linter")
			if sent.Status != protocol.AgentMsgStatusQueued || strings.Contains(sent.Detail, overtimeReceipt) {
				t.Fatalf("a message to the next run = %+v, want queued for the turn's end", sent)
			}
			run.Reply("Changelog written. <!-- attn:state=idle -->")
			if got := run.Prompted(); !strings.Contains(got, inboxDoorbell) || !run.ThroughMod || run.AsUser {
				t.Fatalf("once the next run ended the agent took %q (through the mod: %t), want the inbox doorbell as its next prompt", got, run.ThroughMod)
			}
		})
	}
}

func TestASharedCodexRunPastTwentyMinutesTakesItsMailAndTheUsersWordsInItsRunningTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, run := sharedCodexInATurn(t, w, app)
	codexReportsItsRun(app, run, session)
	w.awaitArmed(sessionmonitor.OvertimeTimer)
	if early := sendAgentMessage(t, cli, "lead", session, "rebase onto main"); early.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a message to a run under 20 minutes = %+v, want queued for the turn's end", early)
	}
	before := shownNow(app, session)

	w.advance(sessionmonitor.OvertimeAfter)
	if got := w.CodexServer().Prompted(run.ConversationID); !strings.Contains(got, inboxDoorbell) || strings.Contains(got, "rebase") {
		t.Fatalf("the running turn took %q, want one inbox doorbell and no message body", got)
	}
	delivered(t, app, session, "check the rounding")
	if got := w.CodexServer().Prompted(run.ConversationID); got != "check the rounding" {
		t.Fatalf("the running turn took %q, want the annotation", got)
	}
	stayedWorkingOnOneTurn(t, app, session, before, func() {
		run.Reply("Rebased. <!-- attn:state=idle -->")
		run.ProgramStatus("state=done:app=codex")
	})
}

func TestAChatsRunPastTwentyMinutesTakesItsMailInItsRunningTurn(t *testing.T) {
	w, _, session, _ := workingACPChat(t)
	cli := w.Client()
	w.awaitArmed(sessionmonitor.OvertimeTimer)
	early := sendAgentMessage(t, cli, "lead", session, "rebase onto main")
	if early.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a message to a run under 20 minutes = %+v, want queued for the turn's end", early)
	}
	w.advance(sessionmonitor.OvertimeAfter)
	if got := w.AwaitACPRead(acpSteer).Text; !strings.Contains(got, inboxDoorbell) || strings.Contains(got, "rebase") {
		t.Fatalf("in overtime the working chat was steered with %q, want one inbox doorbell and no message body", got)
	}
	if got := inboxContents(readInbox(t, cli, session, 0).Items); got != "rebase onto main" {
		t.Fatalf("the chat read %q from its inbox mid-turn, want the queued message", got)
	}
	late := sendAgentMessage(t, cli, "lead", session, "and run the linter")
	if late.Status != protocol.AgentMsgStatusNotified || !strings.Contains(late.Detail, overtimeReceipt) {
		t.Fatalf("a message to a run in overtime = %+v, want notified with %q", late, overtimeReceipt)
	}
}

func TestAPluginDriverRunPastTwentyMinutesKeepsItsMailForTheTurnsEnd(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		w.finishStartupWork()
		app, cli := w.App(), w.Client()
		driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true, "message_delivery": true})
		awaitDriverAvailable(app, "snipe")
		author, _ := spawnDriven(w, app, driver, w.Path("author"))
		recipient, run := spawnDriven(w, app, driver, w.Path("recipient"))
		if err := driver.state(run, 1, protocol.StateWorking); err != nil {
			t.Fatal(err)
		}
		testworld.AwaitSession(app, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

		w.advance(sessionmonitor.OvertimeAfter)
		if observed := explainedOvertime(t, cli, recipient); observed == nil {
			t.Fatal("state explain names no overtime for a plugin run past 20 minutes")
		}
		sent := sendAgentMessage(t, cli, author, recipient, "Rename the flag to ttl_seconds.")
		if sent.Status != protocol.AgentMsgStatusQueued || strings.Contains(sent.Detail, overtimeReceipt) {
			t.Fatalf("a message to a plugin run in overtime = %+v, want queued for the turn's end", sent)
		}
		if err := driver.state(run, 2, protocol.StateIdle); err != nil {
			t.Fatal(err)
		}
		var ring map[string]any
		held := driver.asked("driver.deliver_message", &ring)
		if text := fmt.Sprint(ring); !strings.Contains(text, "attn agent inbox") || strings.Contains(text, "ttl_seconds") {
			t.Fatalf("at the turn's end the driver was asked to deliver %s, want the doorbell", text)
		}
		driver.answer(held, map[string]bool{"ok": true})
	})
}

func TestAPluginDriverRunPastTwentyMinutesStillTakesAnAnnotationThroughItsDriver(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		w.finishStartupWork()
		app := w.App()
		driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true, "message_delivery": true})
		awaitDriverAvailable(app, "snipe")
		session, run := spawnDriven(w, app, driver, w.Path("shop"))
		if err := driver.state(run, 1, protocol.StateWorking); err != nil {
			t.Fatal(err)
		}
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		w.advance(sessionmonitor.OvertimeAfter)

		request := sendFeedback(app, session, "check the rounding")
		var annotation map[string]any
		held := driver.asked("driver.deliver_message", &annotation)
		if text := fmt.Sprint(annotation); !strings.Contains(text, "check the rounding") {
			t.Fatalf("the driver was asked to deliver %s, want the annotation", text)
		}
		driver.answer(held, map[string]bool{"ok": true})
		if result := feedbackResult(app, request); !result.Success || result.Status != "delivered" {
			t.Fatalf("the annotation to a plugin run in overtime was answered %+v, want it delivered through the driver", result)
		}
	})
}
