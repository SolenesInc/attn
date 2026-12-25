package daemon_test

import (
	"bytes"
	"encoding/base64"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

const askGuidanceLead = "open an ask in attn instead of stopping to ask in this conversation"

const cacheAsk = `Deploys empty the cache.

:::question
Which store should keep the cache?
- [ ] Postgres — already deployed
- [ ] Redis — one more service
Recommended: Postgres
:::
`

const landedAsk = `Unit 3 landed on main.

All four checks passed. Nothing to decide.
`

func dismissAsk(app *testworld.Peer, askID string) protocol.AskDismissResultMessage {
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.AskDismissMessage{Cmd: protocol.CmdAskDismiss, RequestID: requestID, AskID: askID},
		protocol.EventAskDismissResult, func(r protocol.AskDismissResultMessage) bool { return r.RequestID == requestID })
}

func TestAnAskWithoutQuestionsIsDismissedAndTellsItsAgentNothing(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		asker := w.terminalClaude(t, app, "shop")
		app.TypeLine(asker.id, "land unit 3")
		w.settle()
		told, err := cli.AskOpen(protocol.SessionID(asker.id), "", landedAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		questioned, err := cli.AskOpen(protocol.SessionID(asker.id), "", cacheAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		asker.reply("Told you. <!-- attn:state=waiting_input -->")
		if s := queriedSession(t, cli, asker.id); !protocol.Deref(s.TurnOwed) {
			t.Fatalf("after its asks the agent reads %+v, want its turn waiting on the user", s)
		}
		given := len(asker.prompts())

		if refused := dismissAsk(app, questioned.ID); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "questions") {
			t.Fatalf("dismissing an ask with a question = %+v, want a refusal naming its questions", refused)
		}
		if dismissed := dismissAsk(app, told.ID); !dismissed.Success {
			t.Fatalf("dismissing failed: %s", protocol.Deref(dismissed.Error))
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return len(m.Asks) == 2 && m.Asks[1].ID == told.ID && m.Asks[1].Reply != nil && protocol.Deref(m.Asks[1].Reply.Dismissed)
		})
		if s := queriedSession(t, cli, asker.id); !protocol.Deref(s.TurnOwed) {
			t.Fatal("dismissing one ask cleared the agent's turn while its question still waits on the user")
		}
		answerCacheAsk(t, app, questioned.ID)
		w.advance(time.Second)
		asker.reply("Postgres it is. <!-- attn:state=waiting_input -->")
		if s := queriedSession(t, cli, asker.id); !protocol.Deref(s.TurnOwed) {
			t.Fatalf("after its answer's run the agent reads %+v, want its turn waiting on the user", s)
		}

		last, err := cli.AskOpen(protocol.SessionID(asker.id), "", landedAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		for range 2 {
			if dismissed := dismissAsk(app, last.ID); !dismissed.Success {
				t.Fatalf("dismissing failed: %s", protocol.Deref(dismissed.Error))
			}
		}
		w.advance(15 * time.Minute)
		if s := queriedSession(t, cli, asker.id); protocol.Deref(s.TurnOwed) || protocol.Deref(s.TurnByAgent) {
			t.Fatalf("after its last ask was dismissed the agent reads %+v, want its turn settled and not handed back", s)
		}
		if took := asker.prompts()[given:]; len(took) != 1 || !strings.Contains(took[0], "Answer: Postgres") {
			t.Fatalf("after the asks the agent was given %q, want the answer alone and nothing about a dismissal", took)
		}
		if left := readInbox(t, cli, asker.id, 0).Items; len(left) != 0 {
			t.Fatalf("after the dismissals the inbox holds %+v, want nothing", left)
		}
		if listed, err := cli.AskList(protocol.SessionID(asker.id)); err != nil || len(listed.Asks) != 0 {
			t.Fatalf("the agent lists %+v (%v), want no open ask", listed, err)
		}
		var shown protocol.AskShowResult
		if err := cli.RunCommand("ask show", protocol.SessionID(asker.id), command.AskShowArgs{Ask: last.ID}, &shown); err != nil {
			t.Fatalf("show: %v", err)
		}
		if outcome := protocol.Deref(shown.Outcome); !strings.Contains(outcome, "dismissed") || !strings.Contains(outcome, "approves nothing") {
			t.Fatalf("the agent reads the outcome %q, want that the user dismissed it and approved nothing", outcome)
		}
	})
}

func TestAnAnsweredAskIsTypedIntoTheAgentsConversationAndHandsItsTurnBack(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr("pick a cache store") })
	agent := w.Launched(asker)
	if guidance := launchGuidance(t, w, agent); !strings.Contains(guidance, askGuidanceLead) {
		t.Fatalf("an agent launched with asks on was not taught them:\n%s", guidance)
	}
	agent.Prompted()
	working := testworld.AwaitSession(app, asker, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	asked, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	if asked.Subject != "Which store should keep the cache?" || len(asked.Parts) != 2 || asked.Parts[1].Question == nil {
		t.Fatalf("the ask reads %+v, want the prose then the question, subject from the question", asked)
	}
	shown := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })
	if shown.Asks[0].ID != asked.ID || string(shown.Asks[0].SessionID) != asker {
		t.Fatalf("the app shows %+v, want %s from %s", shown.Asks[0], asked.ID, asker)
	}
	if listed, err := cli.AskList(protocol.SessionID(asker)); err != nil || !listed.Enabled || len(listed.Asks) != 1 {
		t.Fatalf("the agent lists %+v (%v), want its one open ask", listed, err)
	}

	agent.Reply("Asked about the store. <!-- attn:state=waiting_input -->")
	waiting := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
	})

	requestID := uuid.NewString()
	answerID := uuid.NewString()
	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: asked.ID,
		AnswerID: protocol.Ptr(answerID),
		Answers:  []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
		Note:     protocol.Ptr("Keep it boring."),
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
	if !answered.Success {
		t.Fatalf("answering failed: %s", protocol.Deref(answered.Error))
	}
	replied := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 && m.Asks[0].Reply != nil })
	if reply := replied.Asks[0].Reply; len(reply.Answers) != 1 || !slices.Equal(reply.Answers[0].Picked, []string{"Postgres"}) || protocol.Deref(reply.Note) != "Keep it boring." || reply.AnsweredAt == "" {
		t.Fatalf("the app shows the reply %+v, want Postgres, the note and when it was sent", reply)
	}
	testworld.AwaitStateAfter(app, waiting, func(s protocol.Session) bool { return s.TurnOwed == nil && protocol.Deref(s.TurnByAgent) })
	if listed, err := cli.AskList(protocol.SessionID(asker)); err != nil || len(listed.Asks) != 0 {
		t.Fatalf("after the answer the agent lists %+v (%v), want no open ask", listed, err)
	}
	if err := cli.AskClose(protocol.SessionID(asker), asked.ID, ""); err == nil {
		t.Fatal("the agent withdrew an ask the user already answered")
	}

	typed := agent.Prompted()
	for _, want := range []string{asked.ID, "Which store should keep the cache?", "Answer: Postgres (the recommended choice)", "> Keep it boring."} {
		if !strings.Contains(typed, want) {
			t.Errorf("the agent was typed %q, missing %q", typed, want)
		}
	}
	if strings.Contains(typed, inboxDoorbell) {
		t.Errorf("the agent was typed %q, want the answer alone with nothing else unread", typed)
	}
	if left := readInbox(t, cli, asker, 0).Items; len(left) != 0 {
		t.Errorf("after the answer was typed the inbox still holds %+v", left)
	}

	retried := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "retry-same", AskID: asked.ID,
		AnswerID: protocol.Ptr(answerID),
		Answers:  []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
		Note:     protocol.Ptr("Keep it boring."),
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "retry-same" })
	if !retried.Success {
		t.Fatalf("retrying an answer with the same answer_id failed: %s", protocol.Deref(retried.Error))
	}
	if left := readInbox(t, cli, asker, 0).Items; len(left) != 0 {
		t.Fatalf("retrying the same answer_id queued another inbox item: %+v", left)
	}

	again := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "again", AskID: asked.ID, Answers: []protocol.AskAnswer{}, Note: protocol.Ptr("twice"),
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "again" })
	if again.Success {
		t.Fatal("an answered ask took a second answer")
	}

	agent.Reply("Using Postgres. <!-- attn:state=idle -->")
	idleAfterFirst := testworld.AwaitStateAfter(app, waiting, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	setSetting(t, app, "queue_mode_enabled", "true")
	app.TypeLine(asker, "pick cache and queue stores")
	agent.Prompted()
	askingTwo := testworld.AwaitStateAfter(app, idleAfterFirst, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	firstAsk, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "Cache store", w.Path("shop"))
	if err != nil {
		t.Fatalf("first ask: %v", err)
	}
	secondAsk, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "Queue store", w.Path("shop"))
	if err != nil {
		t.Fatalf("second ask: %v", err)
	}
	agent.Reply("Asked both questions. <!-- attn:state=waiting_input -->")
	bothWaiting := testworld.AwaitStateAfter(app, askingTwo, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
	})
	answerCacheAsk(t, app, firstAsk.ID)
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		for _, a := range m.Asks {
			if a.ID == firstAsk.ID && a.Reply != nil {
				return true
			}
		}
		return false
	})
	if got := agent.Prompted(); !strings.Contains(got, firstAsk.ID) {
		t.Fatalf("after answering first ask, agent got %q, want %s", got, firstAsk.ID)
	}
	handlingFirst := testworld.AwaitStateAfter(app, bothWaiting, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if !protocol.Deref(handlingFirst.TurnOwed) {
		t.Fatalf("queue mode settled the turn while working on %s with %s still unanswered: %+v", firstAsk.ID, secondAsk.ID, handlingFirst)
	}
	agent.Reply("Applied the first answer; waiting on the queue store. <!-- attn:state=waiting_input -->")
	stillWaiting := testworld.AwaitStateAfter(app, handlingFirst, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if !protocol.Deref(stillWaiting.TurnOwed) {
		t.Fatalf("after stopping with %s still unanswered, turn closed: %+v", secondAsk.ID, stillWaiting)
	}
	answerCacheAsk(t, app, secondAsk.ID)
	testworld.AwaitStateAfter(app, stillWaiting, func(s protocol.Session) bool { return s.TurnOwed == nil && protocol.Deref(s.TurnByAgent) })
}

func TestAnAnswerRingsAloneAndTheDoorbellFollowsForTheItemsLeftUnread(t *testing.T) {
	t.Run("rings_alone_then_doorbell", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			setSetting(t, app, "asks_enabled", "true")
			asker := w.terminalClaude(t, app, "shop")
			registerSessions(t, w, cli, "peer")
			asked, err := cli.AskOpen(protocol.SessionID(asker.id), "", cacheAsk, "", w.Path("shop"))
			if err != nil {
				t.Fatalf("ask: %v", err)
			}

			app.TypeLine(asker.id, "move the cache")
			w.settle()
			sendAgentMessage(t, cli, "peer", asker.id, "the staging cache is already Postgres")
			answerCacheAsk(t, app, asked.ID)
			asker.reply("Which store? <!-- attn:state=idle -->")

			rung := asker.prompts()[1:]
			if len(rung) != 1 || !strings.Contains(rung[0], "Answer: Postgres") || strings.Contains(rung[0], inboxDoorbell) {
				t.Fatalf("once its turn ended the agent took %q, want the answer in a ring of its own", rung)
			}
			asker.reply("Postgres it is. <!-- attn:state=idle -->")
			if rung := asker.prompts()[1:]; len(rung) != 2 || !strings.HasSuffix(rung[1], inboxDoorbell) {
				t.Fatalf("after the answer's run the agent took %q, want the doorbell for the peer message next", rung)
			}
			left := readInbox(t, cli, asker.id, 0).Items
			if len(left) != 1 || left[0].Kind != "peer_message" {
				t.Fatalf("the inbox holds %+v, want only the peer message the doorbell rang for", left)
			}
		})
	})
	t.Run("skips_quiet_window", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			setSetting(t, app, "asks_enabled", "true")
			asker := w.terminalClaude(t, app, "shop")
			registerSessions(t, w, cli, "peer")
			asked, err := cli.AskOpen(protocol.SessionID(asker.id), "", cacheAsk, "", w.Path("shop"))
			if err != nil {
				t.Fatalf("ask: %v", err)
			}
			sendAgentMessage(t, cli, "peer", asker.id, "the staging cache is already Postgres")
			asker.reply("Later. <!-- attn:state=idle -->")
			if got := asker.promptsContaining(inboxDoorbell); got != 1 {
				t.Fatalf("the peer message rang %d times, want once: %q", got, asker.prompts())
			}

			w.advance(time.Minute)
			answerCacheAsk(t, app, asked.ID)
			w.settle()
			prompts := asker.prompts()
			if last := prompts[len(prompts)-1]; !strings.Contains(last, "Answer: Postgres") || strings.Contains(last, inboxDoorbell) {
				t.Fatalf("a minute into the doorbell's quiet window the agent was typed %q, want the answer alone", last)
			}

			asker.reply("Using Postgres. <!-- attn:state=idle -->")
			w.advance(4*time.Minute - time.Second)
			if got := asker.promptsContaining(inboxDoorbell); got != 1 {
				t.Fatalf("the answer brought the peer message's reminder forward: %q", asker.prompts())
			}
			w.advance(time.Second)
			if got := asker.promptsContaining(inboxDoorbell); got != 2 {
				t.Fatalf("the peer message's reminder did not ring 5 minutes after its doorbell: %q", asker.prompts())
			}
		})
	})
	t.Run("waits_out_approval_and_inbox", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			setSetting(t, app, "asks_enabled", "true")
			setSetting(t, app, "auto_approve_enabled", "false")
			asker := w.terminalClaude(t, app, "shop")
			registerSessions(t, w, cli, "peer")
			asked, err := cli.AskOpen(protocol.SessionID(asker.id), "", cacheAsk, "", w.Path("shop"))
			if err != nil {
				t.Fatalf("ask: %v", err)
			}
			app.TypeLine(asker.id, "move the cache")
			w.settle()
			terminal := protocol.TerminalID(w.Terminal(asker.id))
			if err := cli.UpdateState(terminal, protocol.StatePendingApproval); err != nil {
				t.Fatal(err)
			}
			w.advance(0)
			if s := queriedSession(t, cli, asker.id); s.State != protocol.SessionStatePendingApproval {
				t.Fatalf("before the answer the agent is %s, want pending_approval", s.State)
			}

			answerCacheAsk(t, app, asked.ID)
			sendAgentMessage(t, cli, "peer", asker.id, "the staging cache is already Postgres")
			if read := readInbox(t, cli, asker.id, 0); inboxContents(read.Items) != "the staging cache is already Postgres" || read.Remaining != 0 {
				t.Fatalf("the agent read %+v from its inbox, want only the peer message, with the answer left to be typed", read)
			}
			w.advance(15 * time.Minute)
			if asker.promptsContaining("Answer: Postgres") != 0 {
				t.Fatalf("while its approval was pending the agent took %q, want the answer to wait for the approval", asker.prompts())
			}

			if err := cli.UpdateStateFromHookEvidence(terminal, protocol.StateWorking, "", "", ""); err != nil {
				t.Fatal(err)
			}
			w.advance(0)
			asker.reply("Moved the cache. <!-- attn:state=idle -->")
			if got := asker.promptsContaining("Answer: Postgres"); got != 1 {
				t.Fatalf("the agent took the answer %d times once the approval cleared and its turn ended, want once: %q", got, asker.prompts())
			}
		})
	})
}

func TestAnAnswerTypedIntoAWorkingAgentAfterARestartLeavesItsResultToTheUser(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		setSetting(t, app, "queue_mode_enabled", "true")
		asker := w.terminalClaude(t, app, "shop")
		asked, err := cli.AskOpen(protocol.SessionID(asker.id), "", cacheAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		app.TypeLine(asker.id, "move the cache")
		asker.term.Heartbeat("busy", "Claude Code")
		w.advance(sessionmonitor.QuietWindow)

		w.restart()
		app = w.App()
		asker.cli = w.Client()
		w.advance(0)
		if s := queriedSession(t, asker.cli, asker.id); s.State != protocol.SessionStateWorking {
			t.Fatalf("after the restart the agent is %s, want still working", s.State)
		}
		answerCacheAsk(t, app, asked.ID)
		asker.reply("Looking at the cache. <!-- attn:state=idle -->")
		if got := asker.promptsContaining("Answer: Postgres"); got != 1 {
			t.Fatalf("the agent working across the restart took the answer %d times once its turn ended, want once: %q", got, asker.prompts())
		}

		w.advance(time.Second)
		asker.reply("Moved the cache to Postgres. <!-- attn:state=waiting_input -->")
		if s := queriedSession(t, asker.cli, asker.id); s.State != protocol.SessionStateWaitingInput || !protocol.Deref(s.TurnOwed) {
			t.Fatalf("the agent stopped %s with turn owed %v, want waiting_input with its turn open for the user", s.State, protocol.Deref(s.TurnOwed))
		}
	})
}

func TestAnAskStoredBeforeDefaultsReadsItsDefaultLineAsContext(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		asker := w.terminalClaude(t, app, "shop")
		const storedBeforeDefaults = ":::question\nWhich store should keep the cache?\nDefault: Postgres\n- [ ] Postgres\n- [ ] Redis\n:::\n"
		var asked []string
		for range 2 {
			opened, err := cli.AskOpen(protocol.SessionID(asker.id), "", cacheAsk, "", w.Path("shop"))
			if err != nil {
				t.Fatalf("ask: %v", err)
			}
			asked = append(asked, opened.ID)
		}
		asker.reply("Asked about the store. <!-- attn:state=idle -->")

		w.stop()
		execOnWorldDB(t, w.Dir, `UPDATE asks SET markdown = ?`, storedBeforeDefaults)
		w.start()
		app, cli = w.App(), w.Client()
		asker.cli = cli

		listed, err := cli.AskList(protocol.SessionID(asker.id))
		if err != nil || len(listed.Asks) != 2 {
			t.Fatalf("the agent lists %+v (%v); want both asks stored before defaults", listed, err)
		}
		shown, err := cli.AskShow(protocol.SessionID(asker.id), asked[0])
		if err != nil {
			t.Fatalf("show %s: %v", asked[0], err)
		}
		if q := shown.Ask.Parts[0].Question; q == nil || q.Default != nil || protocol.Deref(q.Context) != "Default: Postgres" {
			t.Fatalf("the stored ask's question reads %+v; want its Default: line as context and no default", shown.Ask.Parts[0].Question)
		}
		answerCacheAsk(t, app, asked[0])
		w.settle()
		if got := asker.promptsContaining("Answer: Postgres"); got != 1 {
			t.Fatalf("the answer was typed %d times: %q; want once", got, asker.prompts())
		}
		if err := cli.AskClose(protocol.SessionID(asker.id), asked[1], ""); err != nil {
			t.Fatalf("withdraw %s: %v", asked[1], err)
		}
		if listed, err := cli.AskList(protocol.SessionID(asker.id)); err != nil || len(listed.Asks) != 0 {
			t.Fatalf("after the answer and the withdrawal the agent lists %+v (%v); want no open ask", listed, err)
		}
	})
}

func answerCacheAsk(t *testing.T, app *testworld.Peer, askID string) {
	t.Helper()
	requestID := uuid.NewString()
	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: askID,
		Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
	if !answered.Success {
		t.Fatalf("answering failed: %s", protocol.Deref(answered.Error))
	}
}

func TestARepliedAskStaysForADayUnlessItsSessionClosesAndAFollowUpKeepsItsQuestionAndAnswer(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "asks_enabled", "true")
		kept, closed := w.terminalClaude(t, app, "kept"), w.terminalClaude(t, app, "closed")
		replied := map[string]string{}
		for _, agent := range []*terminalClaude{kept, closed} {
			asked, err := agent.cli.AskOpen(protocol.SessionID(agent.id), "", cacheAsk, "Cache store", w.Path("shop"))
			if err != nil {
				t.Fatalf("%s asks: %v", agent.id, err)
			}
			requestID := uuid.NewString()
			answered := testworld.Request(app, protocol.AskAnswerMessage{
				Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: asked.ID,
				Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
				Note:    protocol.Ptr("Keep it boring."),
			}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
			if !answered.Success {
				t.Fatalf("answering failed: %s", protocol.Deref(answered.Error))
			}
			replied[agent.id] = asked.ID
		}
		shownReplies := func(asks []protocol.Ask) []string {
			var ids []string
			for _, a := range asks {
				if a.Reply != nil {
					ids = append(ids, a.ID)
				}
			}
			slices.Sort(ids)
			return ids
		}
		both := []string{replied[kept.id], replied[closed.id]}
		slices.Sort(both)
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return slices.Equal(shownReplies(m.Asks), both) })

		earlier := replied[kept.id]
		openAsk := func(cli *client.Client, session, re string) (*protocol.Ask, error) {
			var opened protocol.Ask
			err := cli.RunCommand("ask", protocol.SessionID(session), command.AskArgs{Markdown: cacheAsk, Re: re, BaseDir: w.Path("shop")}, &opened)
			return &opened, err
		}
		if _, err := openAsk(closed.cli, closed.id, earlier); err == nil || !strings.Contains(err.Error(), "not an ask of this session") {
			t.Fatalf("%s following %s answered %v, want a refusal", closed.id, earlier, err)
		}
		followUp, err := openAsk(kept.cli, kept.id, earlier)
		if err != nil {
			t.Fatalf("follow-up ask: %v", err)
		}
		re := followUp.Re
		if re == nil || re.AskID != earlier || protocol.Deref(re.Subject) != "Cache store" || protocol.Deref(re.AnsweredAt) == "" {
			t.Fatalf("the follow-up follows %+v, want %s, its subject and when it was answered", re, earlier)
		}
		for _, want := range []string{"**1. Which store should keep the cache?**", "Answer: Postgres (the recommended choice)", "> Keep it boring."} {
			if !strings.Contains(protocol.Deref(re.Answer), want) {
				t.Errorf("the follow-up carries the answer %q, missing %q", protocol.Deref(re.Answer), want)
			}
		}

		if result := closeFromApp(app, closed.id); !result.Accepted {
			t.Fatalf("close %s: %+v", closed.id, result)
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return slices.Equal(shownReplies(m.Asks), []string{earlier})
		})

		w.stop()
		w.elapse(23*time.Hour + 30*time.Minute)
		w.start()
		reopened := w.App()
		if shown := shownReplies(reopened.Initial.Asks); !slices.Equal(shown, []string{earlier}) {
			t.Fatalf("23 and a half hours after the answer the app shows replies %v, want the one to %s", shown, kept.id)
		}
		w.advance(time.Hour + time.Minute)
		forgotten := testworld.Await(reopened, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return len(m.Asks) == 1 && m.Asks[0].ID == followUp.ID
		})
		if shown := forgotten.Asks[0]; shown.Re == nil || protocol.Deref(shown.Re.Answer) != protocol.Deref(re.Answer) || protocol.Deref(shown.Re.Subject) != "Cache store" {
			t.Fatalf("after %s was forgotten the app shows %+v, want the follow-up still carrying its question and answer", earlier, shown)
		}

		afterGone, err := openAsk(w.Client(), kept.id, earlier)
		if err != nil {
			t.Fatalf("an ask following the forgotten %s: %v", earlier, err)
		}
		if gone := afterGone.Re; gone == nil || gone.AskID != earlier || gone.Subject != nil || gone.Answer != nil || gone.AnsweredAt != nil {
			t.Fatalf("an ask following the forgotten %s follows %+v, want its id alone", earlier, gone)
		}
	})
}

func TestAsksBelongToTheAskingSessionsProfile(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	home := app.SelectedProfile()
	side := createProfile(app, "Side")
	sideApp := w.AppOn(side.ID)
	homeAsker := w.Spawn(app, fakeagent.Claude, w.Path("home"))
	w.Launched(homeAsker)
	sideAsker := w.Spawn(sideApp, fakeagent.Claude, w.Path("side"))
	w.Launched(sideAsker)
	homeAsk, err := cli.AskOpen(protocol.SessionID(homeAsker), "", cacheAsk, "", w.Path("home"))
	if err != nil {
		t.Fatalf("home ask: %v", err)
	}
	sideAsk, err := cli.AskOpen(protocol.SessionID(sideAsker), "", cacheAsk, "", w.Path("side"))
	if err != nil {
		t.Fatalf("side ask: %v", err)
	}
	only := func(profile, id string) func(protocol.AsksUpdatedMessage) bool {
		return func(m protocol.AsksUpdatedMessage) bool {
			return m.ProfileID == profile && len(m.Asks) == 1 && m.Asks[0].ID == id
		}
	}
	testworld.Await(app, protocol.EventAsksUpdated, only(home, homeAsk.ID))
	testworld.Await(sideApp, protocol.EventAsksUpdated, only(side.ID, sideAsk.ID))

	crossed := testworld.Request(sideApp, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "across", AskID: homeAsk.ID, Answers: []protocol.AskAnswer{}, Note: protocol.Ptr("from the side"),
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "across" })
	if crossed.Success {
		t.Fatal("an app on another profile answered the ask")
	}
	crossedFollowUp := testworld.Request(sideApp, protocol.AskFollowUpMessage{
		Cmd: protocol.CmdAskFollowUp, RequestID: "across-follow-up", AskID: homeAsk.ID, Text: "from the side",
	}, protocol.EventAskFollowUpResult, func(r protocol.AskFollowUpResultMessage) bool { return r.RequestID == "across-follow-up" })
	if crossedFollowUp.Success || !strings.Contains(protocol.Deref(crossedFollowUp.Error), "no longer keeps") {
		t.Fatalf("an app on another profile following up the open ask got %+v, want it refused as forgotten", crossedFollowUp)
	}
	if saved := keepDraft(sideApp, askDraft(homeAsk.ID, 1, &protocol.AskDraft{Note: protocol.Ptr("from the side")})); saved.Success {
		t.Fatal("an app on another profile saved a draft of the ask")
	}

	selectProfile(app, side.ID)
	testworld.Await(app, protocol.EventAsksUpdated, only(side.ID, sideAsk.ID))
	if shown := w.AppOn(home).Initial.Asks; len(shown) != 1 || shown[0].ID != homeAsk.ID {
		t.Fatalf("the home profile starts with %+v, want only its own ask", shown)
	}
}

func TestADelegatesAskIsAboutItsSeedAndItsAnswerIsTypedToTheNextTender(t *testing.T) {
	t.Run("typed_to_next_tender", func(t *testing.T) {
		w := newWorld(t, fakeagent.Codex)
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		cwd := registerDelegationCaller(t, w, cli, "caller")
		seed := plantDelegationSeed(t, cli, "caller", "Migrate the store")
		first, err := cli.Delegate(delegateAtSeed("caller", cwd, seed))
		if err != nil {
			t.Fatal(err)
		}
		w.Launched(string(first.SessionID))

		asked, err := cli.AskOpen(first.SessionID, "", cacheAsk, "", cwd)
		if err != nil {
			t.Fatalf("the delegate asks: %v", err)
		}
		if protocol.Deref(asked.SeedID) != seed || protocol.Deref(asked.SeedTitle) != "Migrate the store" || protocol.Deref(asked.SeedSlug) != "migrate-store" {
			t.Fatalf("the delegate's ask reads %+v, want it about %s", asked, seed)
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return len(m.Asks) == 1 && protocol.Deref(m.Asks[0].SeedID) == seed && protocol.Deref(m.Asks[0].SeedTitle) == "Migrate the store"
		})

		handover := delegateAtSeed("caller", cwd, seed)
		handover.Assignment.Handover = &protocol.DelegateHandover{}
		second, err := cli.Delegate(handover)
		if err != nil {
			t.Fatal(err)
		}
		successor := w.Launched(string(second.SessionID))
		if predFacts, predRaw := attentionFactsOf(t, cli, string(first.SessionID)); slices.ContainsFunc(predFacts.Wakes, func(w struct {
			Kind string `json:"kind"`
			Seed string `json:"seed"`
		}) bool {
			return w.Kind == "ask"
		}) {
			t.Fatalf("after handover the still-live predecessor still owns the ask wake: %s", predRaw)
		}
		if succFacts, succRaw := attentionFactsOf(t, cli, string(second.SessionID)); !slices.ContainsFunc(succFacts.Wakes, func(w struct {
			Kind string `json:"kind"`
			Seed string `json:"seed"`
		}) bool {
			return w.Kind == "ask"
		}) {
			t.Fatalf("after handover the successor does not own the ask wake: %s", succRaw)
		}
		if closed := closeFromApp(app, string(first.SessionID)); !closed.Accepted {
			t.Fatalf("close %s: %+v", first.SessionID, closed)
		}
		if shown := w.App().Initial.Asks; len(shown) != 1 || shown[0].ID != asked.ID || protocol.Deref(shown[0].SeedID) != seed {
			t.Fatalf("after the delegate closed the app shows %+v, want its ask about %s", shown, seed)
		}
		if listed, err := cli.AskList(second.SessionID); err != nil || len(listed.Asks) != 1 || listed.Asks[0].ID != asked.ID {
			t.Fatalf("the seed's next tender lists %+v (%v), want the ask its predecessor filed", listed, err)
		}

		successor.Prompted()
		successor.Reply("Picked up the migration. <!-- attn:state=waiting_input -->")
		testworld.AwaitSession(app, string(second.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
		if _, err := cli.SeedNote("caller", seed, "the schema froze yesterday", "", true, nil); err != nil {
			t.Fatal(err)
		}
		if got := successor.DeliveredPrompt(); !strings.HasSuffix(got, inboxDoorbell) {
			t.Fatalf("the seed's tender was prompted with %q, want the doorbell for the caller's note", got)
		}
		successor.Reply("Noted. <!-- attn:state=waiting_input -->")
		waiting := testworld.AwaitSession(app, string(second.SessionID), func(s protocol.Session) bool {
			return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
		})
		answered := testworld.Request(app, protocol.AskAnswerMessage{
			Cmd: protocol.CmdAskAnswer, RequestID: "answer", AskID: asked.ID,
			Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
		}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "answer" })
		if !answered.Success {
			t.Fatalf("answering failed: %s", protocol.Deref(answered.Error))
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 && m.Asks[0].Reply != nil })
		testworld.AwaitStateAfter(app, waiting, func(s protocol.Session) bool { return s.TurnOwed == nil && protocol.Deref(s.TurnByAgent) })
		if got := successor.DeliveredPrompt(); !strings.Contains(got, "Answer: Postgres (the recommended choice)") || strings.Contains(got, inboxDoorbell) {
			t.Fatalf("the seed's tender was typed %q, want the answer alone", got)
		}
		items := readInbox(t, cli, string(second.SessionID), 0).Items
		if read := inboxContents(items); len(items) != 1 || !strings.Contains(read, seed) || strings.Contains(read, "Answer: Postgres") {
			t.Errorf("the seed's tender read %q, want the older bell about %s and not the typed answer", read, seed)
		}
		successor.Reply("Going with Postgres. <!-- attn:state=waiting_input -->")
		testworld.AwaitSession(app, string(second.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
		if _, err := cli.SeedNote("caller", seed, "the index rebuild is scheduled", "", true, nil); err != nil {
			t.Fatal(err)
		}
		if got := successor.DeliveredPrompt(); !strings.HasSuffix(got, inboxDoorbell) || strings.Contains(got, "Answer: Postgres") {
			t.Fatalf("the next ring typed %q, want the doorbell alone and not the answer again", got)
		}
		notes, err := cli.SeedNotes("", seed, client.SeedNotesQuery{Limit: 2})
		if err != nil || len(notes.Notes) != 2 {
			t.Fatalf("the seed's notes are %+v, %v; want the answer before the newest note", notes, err)
		}
		notes.Notes = notes.Notes[1:]
		answer := notes.Notes[0]
		for _, want := range []string{asked.ID, "Answer: Postgres (the recommended choice)"} {
			if !strings.Contains(answer.Body, want) {
				t.Errorf("the seed's newest note reads %q, missing %q", answer.Body, want)
			}
		}
		if authorSessionOf(answer) != "" || authorMemberOf(answer) != "" {
			t.Errorf("the answer is noted by %q/%q, want the user", authorSessionOf(answer), authorMemberOf(answer))
		}
	})
	t.Run("only_tended_seed", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
		w.Launched(asker)
		registerSessions(t, w, cli, "holder")
		tended := plantSeedAs(t, cli, asker, "Pick the cache store")
		moveDelegationSeed(t, cli, asker, tended, "tend", "")
		held := plantSeedAs(t, cli, asker, "Tune the queue")
		moveDelegationSeed(t, cli, "holder", held, "tend", "")
		untended := plantSeedAs(t, cli, asker, "Nobody has this")

		seedless, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", w.Path("shop"))
		if err != nil || seedless.SeedID != nil {
			t.Fatalf("an agent with no stake asked %+v (%v), want an ask about no seed", seedless, err)
		}
		about, err := cli.AskOpen(protocol.SessionID(asker), tended, cacheAsk, "", w.Path("shop"))
		if err != nil || protocol.Deref(about.SeedID) != tended {
			t.Fatalf("asking about a seed the agent tends = %+v, %v; want it about %s", about, err, tended)
		}
		for seed, refusal := range map[string]string{held: "is being tended by holder", untended: "nobody is tending " + untended} {
			if _, err := cli.AskOpen(protocol.SessionID(asker), seed, cacheAsk, "", w.Path("shop")); err == nil || !strings.Contains(err.Error(), refusal) {
				t.Errorf("asking about %s = %v, want a refusal saying %q", seed, err, refusal)
			}
		}
		if listed, err := cli.AskList(protocol.SessionID(asker)); err != nil || len(listed.Asks) != 2 {
			t.Fatalf("the agent lists %+v (%v), want both its asks", listed, err)
		}
	})
	t.Run("follows_addressee", func(t *testing.T) {
		w := newCrewWorld(t, fakeagent.Claude, fakeagent.Codex)
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")

		plain := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
		w.Launched(plain)
		if _, err := cli.AskOpen(protocol.SessionID(plain), "", cacheAsk, "", w.Path("shop")); err != nil {
			t.Fatalf("ask: %v", err)
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })
		if closed := closeFromApp(app, plain); !closed.Accepted {
			t.Fatalf("close %s: %+v", plain, closed)
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 0 })

		day := startCrew(t, cli, "trellis", "")
		w.Launched(string(day.SessionID))
		asked, err := cli.AskOpen(day.SessionID, "", cacheAsk, "", w.Path("trellis"))
		if err != nil {
			t.Fatalf("crew ask: %v", err)
		}
		switchCrewHarness(t, cli, "trellis", "codex")
		successor := protocol.Deref(crewHandoff(t, cli, string(day.SessionID), "Still waiting on the cache answer.", false).SessionID)
		w.Launched(string(successor))
		if shown := w.App().Initial.Asks; len(shown) != 1 || shown[0].ID != asked.ID || protocol.Deref(shown[0].CrewMember) != "trellis" {
			t.Fatalf("after trellis switched harness the app shows %+v, want its open ask", shown)
		}
		if listed, err := cli.AskList(successor); err != nil || len(listed.Asks) != 1 || listed.Asks[0].ID != asked.ID {
			t.Fatalf("trellis's next session lists %+v (%v), want the ask filed before the switch", listed, err)
		}
	})
}

func TestAHarvestWaitsForAnAsksAnswerButNotForAnAskWithoutQuestionsAndAWitherWithdrawsBoth(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	cwd := registerDelegationCaller(t, w, cli, "caller")
	delegated, err := cli.Delegate(delegateFrom("caller", cwd, "Migrate the store", fakeagent.Codex))
	if err != nil {
		t.Fatal(err)
	}
	delegate := w.Launched(string(delegated.SessionID))
	side := plantSeedAs(t, cli, string(delegated.SessionID), "Tune the queue")
	moveDelegationSeed(t, cli, string(delegated.SessionID), side, "tend", "")
	askWith := func(seed, named, markdown string) protocol.Ask {
		t.Helper()
		asked, err := cli.AskOpen(delegated.SessionID, named, markdown, "", cwd)
		if err != nil || protocol.Deref(asked.SeedID) != seed {
			t.Fatalf("asking about %s = %+v, %v", seed, asked, err)
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return slices.ContainsFunc(m.Asks, func(a protocol.Ask) bool { return a.ID == asked.ID })
		})
		return *asked
	}
	ask := func(seed, named string) protocol.Ask { t.Helper(); return askWith(seed, named, cacheAsk) }
	noLongerShown := func(id string) {
		t.Helper()
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return !slices.ContainsFunc(m.Asks, func(a protocol.Ask) bool { return a.ID == id })
		})
	}

	asked := ask(side, side)
	for _, harvester := range []string{string(delegated.SessionID), "caller"} {
		_, err := cli.SeedTransition(protocol.SessionID(harvester), side, "harvest", "tuned", true, client.SeedTransitionOptions{})
		for _, want := range []string{asked.ID, asked.Subject, "attn ask show " + asked.ID, "end your turn", "attn ask close", "attn seed tend " + side} {
			if err == nil || !strings.Contains(err.Error(), want) {
				t.Fatalf("%s harvested %s with an open ask: %v; want a refusal naming %q", harvester, side, err, want)
			}
		}
	}
	if listed, err := cli.AskList(delegated.SessionID); err != nil || len(listed.Asks) != 1 || listed.Asks[0].ID != asked.ID {
		t.Fatalf("after the refused harvests the asker lists %+v (%v), want %s still open", listed, err, asked.ID)
	}
	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "answer", AskID: asked.ID,
		Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "answer" })
	if !answered.Success {
		t.Fatalf("answering failed: %s", protocol.Deref(answered.Error))
	}
	told, repliedTo := askWith(side, side, landedAsk), askWith(side, side, landedAsk)
	harvested, err := cli.SeedTransition(delegated.SessionID, side, "harvest", "tuned with Postgres", false, client.SeedTransitionOptions{})
	if err != nil || harvested.Seed.Status != "harvested" || len(harvested.ClosedAsks) != 0 {
		t.Fatalf("harvest after the answer = %+v, %v; want it harvested with no ask withdrawn", harvested, err)
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		return len(m.Asks) == 2 && !slices.ContainsFunc(m.Asks, func(a protocol.Ask) bool {
			return a.Reply != nil || a.Stranded != nil || (a.ID != told.ID && a.ID != repliedTo.ID)
		})
	})
	if listed, err := cli.AskList(delegated.SessionID); err != nil || len(listed.Asks) != 2 || listed.Asks[0].ID != told.ID {
		t.Fatalf("after its harvest the asker lists %+v (%v), want %s and %s, which it can still amend or withdraw", listed, err, told.ID, repliedTo.ID)
	}
	delegate.Prompted()
	rests := func(said string) {
		t.Helper()
		mark := len(app.Log())
		delegate.Reply(said + " <!-- attn:state=waiting_input -->")
		testworld.AwaitSessionSince(app, mark, string(delegated.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	}
	if got := delegate.DeliveredPrompt(); !strings.Contains(got, "Answer: Postgres") {
		t.Fatalf("in its first turn the asker was typed %q, want the answer to %s", got, asked.ID)
	}
	rests("Tuned the queue with Postgres.")
	replied := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "reply", AskID: repliedTo.ID, Answers: []protocol.AskAnswer{}, Note: protocol.Ptr("Keep the old index too."),
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "reply" })
	if !replied.Success {
		t.Fatalf("replying to an ask that outlived its seed's harvest failed: %s", protocol.Deref(replied.Error))
	}
	if got := delegate.DeliveredPrompt(); !strings.Contains(got, "Keep the old index too.") || strings.Contains(got, "would reach no agent") {
		t.Fatalf("after the user's reply the asker was typed %q, want the reply as its own", got)
	}
	rests("Kept it.")
	if dismissed := dismissAsk(app, told.ID); !dismissed.Success {
		t.Fatalf("dismissing an ask that outlived its seed's harvest failed: %s", protocol.Deref(dismissed.Error))
	}
	followedUp := testworld.Request(app, protocol.AskFollowUpMessage{
		Cmd: protocol.CmdAskFollowUp, RequestID: "late", AskID: told.ID, Text: "One more thing: drop the cache.",
	}, protocol.EventAskFollowUpResult, func(r protocol.AskFollowUpResultMessage) bool { return r.RequestID == "late" })
	if !followedUp.Success || protocol.Deref(followedUp.Holder) != delegated.SessionID {
		t.Fatalf("a follow-up on the dismissed ask = %+v, want it taken by the asker %s", followedUp, delegated.SessionID)
	}
	if got := delegate.DeliveredPrompt(); !strings.Contains(got, "One more thing: drop the cache.") {
		t.Fatalf("after the user's follow-up the asker was typed %q, want the follow-up", got)
	}
	log, err := cli.SeedNotes(delegated.SessionID, side, client.SeedNotesQuery{})
	if err != nil || !slices.ContainsFunc(log.Notes, func(n protocol.SeedNote) bool {
		return n.Kind == "note" && strings.Contains(n.Body, told.ID) && strings.Contains(n.Body, "dismissed")
	}) {
		t.Fatalf("the seed's log reads %+v (%v), want a note that the user dismissed %s", log, err, told.ID)
	}

	byUser := plantSeedAs(t, cli, string(delegated.SessionID), "Trim the logs")
	moveDelegationSeed(t, cli, string(delegated.SessionID), byUser, "tend", "")
	userAsked := ask(byUser, byUser)
	moved := testworld.Request(app, protocol.SeedTransitionMessage{
		Cmd: protocol.CmdSeedTransition, RequestID: protocol.Ptr("user-harvest"), SeedID: byUser, Verb: "harvest", Reason: protocol.Ptr("not needed"), Force: protocol.Ptr(true),
	}, protocol.EventSeedTransitionResult, func(m protocol.SeedTransitionResultMessage) bool { return m.RequestID == "user-harvest" })
	if !moved.Success || moved.Seed == nil || moved.Seed.Status != "harvested" {
		t.Fatalf("the user's harvest of %s = %+v (%s), want it harvested", byUser, moved, protocol.Deref(moved.Error))
	}
	noLongerShown(userAsked.ID)

	stakeAsk, stakeTold := ask(delegated.SeedID, ""), askWith(delegated.SeedID, "", landedAsk)
	withered, err := cli.SeedTransition(delegated.SessionID, delegated.SeedID, "wither", "superseded", false, client.SeedTransitionOptions{})
	if err != nil || len(withered.ClosedAsks) != 2 ||
		!slices.Contains(withered.ClosedAsks, protocol.SeedClosedAsk{ID: stakeAsk.ID, Subject: stakeAsk.Subject}) ||
		!slices.Contains(withered.ClosedAsks, protocol.SeedClosedAsk{ID: stakeTold.ID, Subject: stakeTold.Subject}) {
		t.Fatalf("wither = %+v, %v; want it to name %s and %s as withdrawn", withered, err, stakeAsk.ID, stakeTold.ID)
	}
	noLongerShown(stakeAsk.ID)
	if after, err := cli.AskOpen(delegated.SessionID, "", cacheAsk, "", cwd); err != nil || after.SeedID != nil {
		t.Errorf("a delegate whose stake withered asked %+v (%v), want an ask about no seed", after, err)
	}
}

func TestAnAgentReadsAndWithdrawsTheAsksOfTheAgentsItOversees(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	cwd := registerDelegationCaller(t, w, cli, "caller")
	registerSessions(t, w, cli, "outsider")
	seed := plantDelegationSeed(t, cli, "caller", "Migrate the store")
	delegated, err := cli.Delegate(delegateAtSeed("caller", cwd, seed))
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(delegated.SessionID))
	asked, err := cli.AskOpen(delegated.SessionID, "", cacheAsk, "", cwd)
	if err != nil {
		t.Fatalf("the delegate asks: %v", err)
	}
	if _, err := cli.AskOpen("caller", "", cacheAsk, "Caller's own", cwd); err != nil {
		t.Fatalf("the dispatcher asks: %v", err)
	}
	startConfiguredChief(t, w, cli)
	chief := chiefSession(t, cli)
	side := createProfile(app, "Side")
	sideAsker := w.Spawn(w.AppOn(side.ID), fakeagent.Claude, w.Path("side"))
	w.Launched(sideAsker)
	sideAsk, err := cli.AskOpen(protocol.SessionID(sideAsker), "", cacheAsk, "", w.Path("side"))
	if err != nil {
		t.Fatalf("the side profile's agent asks: %v", err)
	}

	listed, err := cli.AskList("caller")
	if err != nil || len(listed.Asks) != 1 || listed.Asks[0].Subject != "Caller's own" {
		t.Fatalf("the dispatcher lists %+v (%v), want only its own ask among its asks", listed, err)
	}
	if len(listed.Overseen) != 1 || listed.Overseen[0].Ask.ID != asked.ID || string(listed.Overseen[0].From.Ref) != "session:"+string(delegated.SessionID) {
		t.Fatalf("the dispatcher oversees %+v, want %s from %s", listed.Overseen, asked.ID, delegated.SessionID)
	}
	shown, err := cli.AskShow("caller", asked.ID)
	if err != nil || shown.Held || !protocol.Deref(shown.Overseen) || shown.Markdown != cacheAsk || protocol.Deref(shown.Ask.SeedID) != seed {
		t.Fatalf("the dispatcher reads %+v (%v), want the delegate's ask about %s, overseen and not held", shown, err, seed)
	}
	if own, err := cli.AskShow(delegated.SessionID, asked.ID); err != nil || !own.Held {
		t.Fatalf("the delegate reads its own ask as %+v (%v), want it held", own, err)
	}
	opened, err := cli.SeedShow("caller", seed)
	if err != nil || len(opened.OpenAsks) != 1 || opened.OpenAsks[0] != (protocol.SeedOpenAsk{ID: asked.ID, Subject: asked.Subject, CreatedAt: asked.CreatedAt}) {
		t.Fatalf("seed show lists the open asks %+v (%v), want %s", opened.OpenAsks, err, asked.ID)
	}

	if outside, err := cli.AskList("outsider"); err != nil || len(outside.Overseen) != 0 {
		t.Fatalf("a session outside the chain oversees %+v (%v), want none", outside.Overseen, err)
	}
	if _, err := cli.AskShow("outsider", asked.ID); err == nil {
		t.Fatal("a session outside the chain read the delegate's ask")
	}
	if err := cli.AskClose("outsider", asked.ID, "not mine"); err == nil {
		t.Fatal("a session outside the chain withdrew the delegate's ask")
	}

	byChief, err := cli.AskList(chief)
	if err != nil || len(byChief.Overseen) != 2 || slices.ContainsFunc(byChief.Overseen, func(o protocol.OverseenAsk) bool { return o.Ask.ID == sideAsk.ID }) {
		t.Fatalf("the chief oversees %+v (%v), want the two asks of its profile and none of another", byChief.Overseen, err)
	}
	if _, err := cli.AskShow(chief, sideAsk.ID); err == nil {
		t.Fatal("the chief read an ask of another profile")
	}
	if _, err := cli.AskShow(chief, asked.ID); err != nil {
		t.Fatalf("the chief reads the delegate's ask: %v", err)
	}

	if err := cli.AskClose("caller", asked.ID, ""); err == nil || !strings.Contains(err.Error(), "-m") {
		t.Fatalf("the dispatcher withdrew its delegate's ask without a reason: %v", err)
	}
	const why = "The user already chose Postgres in the plot."
	if err := cli.AskClose("caller", asked.ID, why); err != nil {
		t.Fatalf("the dispatcher withdraws its delegate's ask: %v", err)
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		return !slices.ContainsFunc(m.Asks, func(a protocol.Ask) bool { return a.ID == asked.ID })
	})
	mail := inboxContents(readInbox(t, cli, string(delegated.SessionID), 0).Items)
	for _, want := range []string{asked.ID, why} {
		if !strings.Contains(mail, want) {
			t.Errorf("the delegate's mail reads %q, missing %q", mail, want)
		}
	}
	notes, err := cli.SeedNotes("caller", seed, client.SeedNotesQuery{Limit: 1})
	if err != nil || len(notes.Notes) != 1 || !strings.Contains(notes.Notes[0].Body, why) || authorSessionOf(notes.Notes[0]) != "caller" {
		t.Fatalf("the seed's newest note is %+v (%v), want the dispatcher's withdrawal saying why", notes, err)
	}
	if closed, err := cli.SeedShow("caller", seed); err != nil || len(closed.OpenAsks) != 0 {
		t.Fatalf("after the withdrawal seed show lists %+v (%v), want no open asks", closed.OpenAsks, err)
	}
}

func TestAnAgentAmendsItsOpenAskAndTheUserSeesTheUpdateUnderTheSameQuestions(t *testing.T) {
	t.Run("updates_under_same_questions", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
		w.Launched(asker)
		other := w.Spawn(app, fakeagent.Claude, w.Path("other"))
		w.Launched(other)
		asked, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })

		const changed = "Redis already runs in staging, so it adds no service there."
		amended, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, changed, w.Path("shop"))
		if err != nil {
			t.Fatalf("amend: %v", err)
		}
		if len(amended.Parts) != 3 || protocol.Deref(amended.Parts[2].Markdown) != changed || amended.Parts[2].AmendedAt == nil {
			t.Fatalf("amend answered the parts %+v, want the ask's two then the amendment with its time", amended.Parts)
		}
		shown := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return len(m.Asks) == 1 && len(m.Asks[0].Parts) == 3
		})
		parts := shown.Asks[0].Parts
		if shown.Asks[0].ID != asked.ID || parts[1].Question == nil || parts[1].Question.Key != "q1" || parts[2].Question != nil {
			t.Fatalf("the app shows %+v, want %s with its question still q1 and the amendment after it", shown.Asks[0], asked.ID)
		}
		if at := parts[2].AmendedAt; at == nil || at.Before(time.Now().Add(-time.Minute)) {
			t.Fatalf("the amendment shows the time %v, want when it was added", at)
		}
		if shown.Asks[0].CreatedAt != asked.CreatedAt || shown.Asks[0].Subject != asked.Subject {
			t.Fatalf("the amended ask reads %+v, want its place and subject kept from %+v", shown.Asks[0], asked)
		}

		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, ":::question\nAnd the queue?\n- [ ] Kafka\n- [ ] SQS\n:::\n", w.Path("shop")); err == nil || !strings.Contains(err.Error(), "another ask") {
			t.Fatalf("an amendment with a question block answered %v, want a refusal that says to open another ask", err)
		}
		if _, err := cli.AskAmend(protocol.SessionID(other), asked.ID, "Not mine to change.", w.Path("other")); err == nil {
			t.Fatal("a session that may not close the ask amended it")
		}
		if err := os.MkdirAll(w.Path("elsewhere"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(w.Path("elsewhere", "board.png"), []byte("png"), 0o644); err != nil {
			t.Fatal(err)
		}
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "See ![the board](board.png)", w.Path("elsewhere")); err == nil || !strings.Contains(err.Error(), "absolute path") {
			t.Fatalf("an amendment from another folder showing a relative image answered %v, want a refusal that asks for an absolute path", err)
		}
		filling := strings.Repeat("x", ask.MaxMarkdownBytes-len(cacheAsk)-len(changed)+1)
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, filling, w.Path("shop")); err == nil || !strings.Contains(err.Error(), "amendments included") {
			t.Fatalf("an amendment past the ask's markdown limit answered %v, want a refusal that counts the amendments", err)
		}
		shot := bytes.Repeat([]byte("p"), ask.MaxImageBytes/2+1)
		for _, name := range []string{"first.png", "second.png"} {
			if err := os.WriteFile(w.Path("shop", name), shot, 0o644); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "![first](first.png)", w.Path("shop")); err != nil {
			t.Fatalf("amend with an image: %v", err)
		}
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "![second](second.png)", w.Path("shop")); err == nil || !strings.Contains(err.Error(), "max_ask_image_bytes") {
			t.Fatalf("an amendment past the ask's image limit answered %v, want a refusal that counts the images it holds", err)
		}
		if listed, err := cli.AskShow(protocol.SessionID(asker), asked.ID); err != nil || len(listed.Ask.Parts) != 4 {
			t.Fatalf("after the refusals the agent reads %+v (%v), want the two amendments taken", listed, err)
		}

		answered := testworld.Request(app, protocol.AskAnswerMessage{
			Cmd: protocol.CmdAskAnswer, RequestID: "answer", AskID: asked.ID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Redis"}}},
		}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "answer" })
		if !answered.Success {
			t.Fatalf("answering the amended ask failed: %s", protocol.Deref(answered.Error))
		}
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "Too late.", w.Path("shop")); err == nil {
			t.Fatal("an amendment to an ask the user already answered was taken")
		}
	})
	t.Run("cannot_replace_existing_image", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.TrustedApp(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
		w.Launched(asker)
		original, replacement := bytes.Repeat([]byte("old"), 100), bytes.Repeat([]byte("new"), 100)
		for name, data := range map[string][]byte{"shot.png": original, "other.png": replacement} {
			if err := os.WriteFile(w.Path("shop", name), data, 0o644); err != nil {
				t.Fatal(err)
			}
		}
		asked, err := cli.AskOpen(protocol.SessionID(asker), "", "The banner:\n\n![before](shot.png)"+askQuestion, "", w.Path("shop"),
			protocol.AskImage{Path: w.Path("shop", "shot.png"), DataBase64: base64.StdEncoding.EncodeToString(original)})
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		savedImage := func(imagePath string) []byte {
			t.Helper()
			return w.ReadFile(app, testworld.PictureOf(asked.ID, imagePath))
		}

		if err := os.WriteFile(w.Path("shop", "shot.png"), replacement, 0o644); err != nil {
			t.Fatal(err)
		}
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "Moved it: ![after](shot.png)", w.Path("shop")); err == nil || !strings.Contains(err.Error(), w.Path("shop", "shot.png")) || !strings.Contains(err.Error(), "another name") {
			t.Fatalf("an amendment naming a held image's path with new bytes answered %v, want a refusal that names the path and says to use another name", err)
		}
		if got := savedImage(w.Path("shop", "shot.png")); !bytes.Equal(got, original) {
			t.Fatalf("after the refusal the ask's image holds %d bytes, want the original %d", len(got), len(original))
		}
		if listed, err := cli.AskShow(protocol.SessionID(asker), asked.ID); err != nil || len(listed.Ask.Parts) != 2 {
			t.Fatalf("after the refusal the agent reads %+v (%v), want no amendment taken", listed, err)
		}

		if err := os.WriteFile(w.Path("shop", "shot.png"), original, 0o644); err != nil {
			t.Fatal(err)
		}
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "Still the same: ![before](shot.png)", w.Path("shop")); err != nil {
			t.Fatalf("an amendment naming a held image's path with the same bytes answered %v, want it taken", err)
		}
		if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "Moved it: ![after](other.png)", w.Path("shop")); err != nil {
			t.Fatalf("an amendment with a new image path answered %v, want it taken", err)
		}
		if got := savedImage(w.Path("shop", "shot.png")); !bytes.Equal(got, original) {
			t.Errorf("the first image holds %d bytes, want the original %d", len(got), len(original))
		}
		if got := savedImage(w.Path("shop", "other.png")); !bytes.Equal(got, replacement) {
			t.Errorf("the new image holds %d bytes, want its %d", len(got), len(replacement))
		}
	})
}

func TestAnAmendmentThatLosesToTheAnswerLeavesTheAnsweredAsksPictures(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app := w.TrustedApp()
		setSetting(t, app, "asks_enabled", "true")
		asker := w.terminalClaude(t, app, "shop")
		before, after := []byte("the banner before"), []byte("the banner after")
		for name, data := range map[string][]byte{"before.png": before, "after.png": after} {
			if err := os.WriteFile(w.Path("shop", name), data, 0o644); err != nil {
				t.Fatal(err)
			}
		}
		asked, err := asker.cli.AskOpen(protocol.SessionID(asker.id), "", "The banner:\n\n![before](before.png)\n\n"+cacheAsk, "", w.Path("shop"),
			protocol.AskImage{Path: w.Path("shop", "before.png"), DataBase64: base64.StdEncoding.EncodeToString(before)})
		if err != nil {
			t.Fatalf("ask: %v", err)
		}

		written := w.PauseAt(pausepoint.AskAmendmentImagesWritten)
		amended := make(chan error, 1)
		go func() {
			_, err := asker.cli.AskAmend(protocol.SessionID(asker.id), asked.ID, "Moved it: ![after](after.png)", w.Path("shop"))
			amended <- err
		}()
		written.Await()
		answerCacheAsk(t, app, asked.ID)
		written.Release()
		if err := <-amended; err == nil || !strings.Contains(err.Error(), "already answered or withdrawn") {
			t.Fatalf("the amendment that lost to the answer = %v, want it refused", err)
		}

		if got := w.ReadFile(app, testworld.PictureOf(asked.ID, w.Path("shop", "before.png"))); !bytes.Equal(got, before) {
			t.Errorf("the answered ask shows %q as its picture, want %q", got, before)
		}
		if kept, err := os.ReadDir(filepath.Join(filepath.Dir(w.Socket), "asks", asked.ID)); err != nil || len(kept) != 1 {
			t.Errorf("the answered ask holds the files %v (%v), want only the picture it was opened with", kept, err)
		}
	})
}

func TestAFollowUpOnARepliedSeedAskIsTypedToTheSeedsTenderNowOrWaitsForItsNextTender(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	cwd := registerDelegationCaller(t, w, cli, "caller")
	seed := plantDelegationSeed(t, cli, "caller", "Migrate the store")
	first, err := cli.Delegate(delegateAtSeed("caller", cwd, seed))
	if err != nil {
		t.Fatal(err)
	}
	delegate := w.Launched(string(first.SessionID))
	asked, err := cli.AskOpen(first.SessionID, "", cacheAsk, "", cwd)
	if err != nil {
		t.Fatalf("the delegate asks: %v", err)
	}
	followUp := func(requestID, submissionID, askID, text string) protocol.AskFollowUpResultMessage {
		return testworld.Request(app, protocol.AskFollowUpMessage{
			Cmd: protocol.CmdAskFollowUp, RequestID: requestID, FollowUpID: protocol.Ptr(submissionID), AskID: askID, Text: text,
		}, protocol.EventAskFollowUpResult, func(r protocol.AskFollowUpResultMessage) bool { return r.RequestID == requestID })
	}
	if early := followUp("early", "early", asked.ID, "Redis after all"); early.Success || !strings.Contains(protocol.Deref(early.Error), "answer it instead") {
		t.Fatalf("a follow-up on the open ask got %+v, want it refused in favour of an answer", early)
	}

	delegate.Prompted()
	delegate.Reply("Asked about the store. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, string(first.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	answerCacheAsk(t, app, asked.ID)
	if got := delegate.DeliveredPrompt(); !strings.Contains(got, "Answer: Postgres") {
		t.Fatalf("the first tender was typed %q, want the answer", got)
	}

	handover := delegateAtSeed("caller", cwd, seed)
	handover.Assignment.Handover = &protocol.DelegateHandover{}
	second, err := cli.Delegate(handover)
	if err != nil {
		t.Fatal(err)
	}
	successor := w.Launched(string(second.SessionID))
	if closed := closeFromApp(app, string(first.SessionID)); !closed.Accepted {
		t.Fatalf("close %s: %+v", first.SessionID, closed)
	}
	successor.Prompted()
	successor.Reply("Picked up the migration. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, string(second.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })

	if sent := followUp("later", "later", asked.ID, "Redis after all: the cache is hot."); !sent.Success || protocol.Deref(sent.Holder) != second.SessionID {
		t.Fatalf("the follow-up got %+v, want it taken and sent to the seed's tender now, %s", sent, second.SessionID)
	}
	typed := successor.DeliveredPrompt()
	for _, want := range []string{asked.ID, "followed up", "> Redis after all: the cache is hot."} {
		if !strings.Contains(typed, want) {
			t.Errorf("the seed's tender now was typed %q, missing %q", typed, want)
		}
	}
	notes, err := cli.SeedNotes("", seed, client.SeedNotesQuery{Limit: 1})
	if err != nil || len(notes.Notes) != 1 || !strings.Contains(notes.Notes[0].Body, "> Redis after all: the cache is hot.") {
		t.Fatalf("the seed's newest note is %+v (%v), want the follow-up", notes, err)
	}
	if authorSessionOf(notes.Notes[0]) != "" || authorMemberOf(notes.Notes[0]) != "" {
		t.Errorf("the follow-up is noted by %q/%q, want the user", authorSessionOf(notes.Notes[0]), authorMemberOf(notes.Notes[0]))
	}

	for _, attempt := range []struct {
		request, submission string
		notes               int
	}{
		{"retry", "later", 1}, {"new", "another-follow-up", 2},
	} {
		if got := followUp(attempt.request, attempt.submission, asked.ID, "Redis after all: the cache is hot."); !got.Success {
			t.Fatalf("send %s: %+v", attempt.request, got)
		}
		all, err := cli.SeedNotes("", seed, client.SeedNotesQuery{})
		if err != nil {
			t.Fatal(err)
		}
		var copies int
		for _, note := range all.Notes {
			if strings.Contains(note.Body, "> Redis after all: the cache is hot.") {
				copies++
			}
		}
		if copies != attempt.notes {
			t.Fatalf("after %s got %d follow-up notes, want %d", attempt.request, copies, attempt.notes)
		}
	}

	if _, err := cli.SeedTransition(second.SessionID, seed, "park", "waiting on review", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatal(err)
	}
	if parked := followUp("parked", "parked", asked.ID, "And keep the old keys."); !parked.Success || parked.Holder != nil {
		t.Fatalf("a follow-up while no one tends the seed got %+v, want it taken with no holder, waiting for the next tender", parked)
	}
	if _, err := cli.SeedTransition(second.SessionID, seed, "wither", "superseded", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatal(err)
	}
	if forgotten := followUp("forgotten", "forgotten", asked.ID, "one more thing"); forgotten.Success || !strings.Contains(protocol.Deref(forgotten.Error), "no longer keeps") {
		t.Fatalf("a follow-up on a forgotten ask got %+v, want it refused", forgotten)
	}
}

func TestAnAgentWaitingOnTheUserCannotLetGoOfItsSeedOrCloseItselfButItsOverseerCan(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	cwd := registerDelegationCaller(t, w, cli, "caller")
	delegated, err := cli.Delegate(delegateFrom("caller", cwd, "Migrate the store", fakeagent.Codex))
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(delegated.SessionID))
	asker := delegated.SessionID
	stakeAsk, err := cli.AskOpen(asker, "", cacheAsk, "", cwd)
	if err != nil || protocol.Deref(stakeAsk.SeedID) != delegated.SeedID {
		t.Fatalf("the delegate asked %+v (%v), want an ask about its stake", stakeAsk, err)
	}
	refusedNaming := func(what string, err error, ask *protocol.Ask, wants ...string) {
		t.Helper()
		for _, want := range append([]string{ask.ID, ask.Subject, "end your turn", "attn ask close"}, wants...) {
			if err == nil || !strings.Contains(err.Error(), want) {
				t.Fatalf("%s with an open ask: %v; want a refusal naming %q", what, err, want)
			}
		}
	}

	for _, verb := range []string{"park", "replant"} {
		_, err := cli.SeedTransition(asker, delegated.SeedID, verb, "", false, client.SeedTransitionOptions{})
		refusedNaming("the tender's "+verb, err, stakeAsk, "attn ask show "+stakeAsk.ID, verb+" after you act on the answer")
	}
	_, err = cli.SeedTransition(asker, delegated.SeedID, "harvest", "", false, client.SeedTransitionOptions{WhenMerged: true, PullRequestURL: shopPull(7)})
	refusedNaming("arming the harvest on merge", err, stakeAsk, "--when-merged")
	_, err = cli.AgentClose(string(asker), asker, "done")
	refusedNaming("the delegate's close of itself", err, stakeAsk, delegated.SeedID)
	if shown := seedStatus(t, cli, delegated.SeedID); shown != "growing" {
		t.Fatalf("after the refusals the stake is %q, want growing", shown)
	}

	moveDelegationSeed(t, cli, "caller", delegated.SeedID, "park", "")
	seedless, err := cli.AskOpen(asker, "", cacheAsk, "", cwd)
	if err != nil || seedless.SeedID != nil {
		t.Fatalf("after its overseer parked the stake the delegate asked %+v (%v), want an ask about no seed", seedless, err)
	}
	told, err := cli.AskOpen(asker, "", landedAsk, "", cwd)
	if err != nil {
		t.Fatalf("telling the user about no seed: %v", err)
	}
	_, err = cli.AgentClose(string(asker), asker, "done")
	refusedNaming("the delegate's close of itself", err, seedless, "yet to dismiss "+told.ID)
	if _, err := cli.AgentClose(string(asker), "caller", "work cancelled"); err != nil {
		t.Fatalf("the overseer's close of the delegate: %v", err)
	}
}

const conditionalNumericAsk = `Rollout settings.

:::question mode
Which rollout mode?
- [ ] Simple
- [ ] Custom
Recommended: Simple
:::

:::question-int workers
How many workers?
When: mode = Custom
Min: 1
Max: 16
Recommended: 4
:::

:::question-file trace
Attach a trace
When: mode = Custom
:::
`

func TestConditionalAndNumericAskValidationReplyAndHiddenAttachmentDiscard(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.TrustedApp(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		asker := w.terminalClaude(t, app, "shop")

		asked, err := cli.AskOpen(protocol.SessionID(asker.id), "", conditionalNumericAsk, "Rollout settings", w.Path("shop"))
		if err != nil {
			t.Fatalf("open conditional ask: %v", err)
		}
		if len(asked.Parts) != 4 || asked.Parts[1].Question.Key != "mode" || asked.Parts[2].Question.Key != "workers" || asked.Parts[2].Question.Kind != protocol.AskQuestionKindNumber {
			t.Fatalf("opened ask parts = %+v, want mode, workers (number), trace (file)", asked.Parts)
		}

		// Upload a file to the conditional file question, then switch to Simple so trace is hidden.
		owner := protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: asked.ID}
		hiddenFile := answerFile(t, app, owner, "trace.log", []byte("trace payload"), true)

		// Submitting an answer for an inactive question is refused.
		inactive := testworld.Request(app, protocol.AskAnswerMessage{
			Cmd: protocol.CmdAskAnswer, RequestID: "inactive", AskID: asked.ID,
			Answers: []protocol.AskAnswer{
				{Key: "mode", Picked: []string{"Simple"}},
				{Key: "workers", Picked: []string{}, Text: protocol.Ptr("4")},
			},
		}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "inactive" })
		if inactive.Success || !strings.Contains(protocol.Deref(inactive.Error), "question workers is not active") {
			t.Fatalf("inactive answer = %+v, want refusal", inactive)
		}

		// Submitting an out-of-range numeric answer for an active numeric question is refused.
		badNum := testworld.Request(app, protocol.AskAnswerMessage{
			Cmd: protocol.CmdAskAnswer, RequestID: "bad-num", AskID: asked.ID,
			Answers: []protocol.AskAnswer{
				{Key: "mode", Picked: []string{"Custom"}},
				{Key: "workers", Picked: []string{}, Text: protocol.Ptr("99")},
			},
		}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "bad-num" })
		if badNum.Success || !strings.Contains(protocol.Deref(badNum.Error), "must be between 1 and 16") {
			t.Fatalf("out-of-range answer = %+v, want refusal", badNum)
		}

		// Submitting Simple omits hidden workers and trace, and discards the uncommitted trace file.
		ok := testworld.Request(app, protocol.AskAnswerMessage{
			Cmd: protocol.CmdAskAnswer, RequestID: "simple", AskID: asked.ID,
			Answers: []protocol.AskAnswer{{Key: "mode", Picked: []string{"Simple"}}},
		}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "simple" })
		if !ok.Success {
			t.Fatalf("answering Simple failed: %s", protocol.Deref(ok.Error))
		}
		w.settle()
		prompts := asker.prompts()
		last := prompts[len(prompts)-1]
		if !strings.Contains(last, "## 1. Which rollout mode?\n\nAnswer: Simple (the recommended choice)") {
			t.Errorf("typed reply = %q, want Simple answer", last)
		}
		if strings.Contains(last, "How many workers?") || strings.Contains(last, "Attach a trace") {
			t.Errorf("typed reply should omit hidden conditional questions:\n%s", last)
		}

		// Follow-up ask (--re) also omits inactive conditional questions in its summary.
		var followUp protocol.Ask
		if err := cli.RunCommand("ask", protocol.SessionID(asker.id), command.AskArgs{Markdown: cacheAsk, Re: asked.ID, BaseDir: w.Path("shop")}, &followUp); err != nil {
			t.Fatalf("follow-up ask: %v", err)
		}
		if followUp.Re == nil || strings.Contains(protocol.Deref(followUp.Re.Answer), "How many workers?") {
			t.Fatalf("follow-up Re.Answer = %q, want hidden questions omitted", protocol.Deref(followUp.Re.Answer))
		}

		// Restarting the daemon cleans up the discarded uncommitted hidden attachment from disk.
		w.restart()
		if found, err := filepath.Glob(filepath.Join(filepath.Dir(w.Socket), "attachments", "*", hiddenFile)); err != nil || len(found) != 0 {
			t.Fatalf("after restart, discarded hidden attachment files = %v (%v), want none", found, err)
		}
	})
}
