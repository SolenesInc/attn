package daemon_test

import (
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *pushedPhone) expectLoud(kind, text string) {
	p.t.Helper()
	for {
		push, note := p.nextFrame()
		if push.Silent {
			continue
		}
		if note.Kind != kind || note.Text != text {
			p.t.Fatalf("the next push that sounds is %s %q, want %s %q", note.Kind, note.Text, kind, text)
		}
		return
	}
}

func showApp(app *testworld.Peer, visible bool) {
	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: visible})
}

func showChatOnHome(app *testworld.Peer) {
	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true})
}

type botAgent struct {
	harness fakeagent.Harness
	answer  func(w *world, words, reply string) string
	failing string
	fail    func(w *world)
}

func botAgents() []botAgent {
	return []botAgent{
		{
			harness: fakeagent.Claude,
			answer: func(w *world, _, reply string) string {
				w.HeadlessTask().Answer(reply)
				first, _, _ := strings.Cut(reply, "\n")
				return first
			},
			failing: "and the gas?",
			fail:    func(w *world) { w.HeadlessTask().Fail("the agent stopped") },
		},
		{
			harness: fakeagent.Codex,
			answer:  func(_ *world, words, _ string) string { return "you said: " + words },
			failing: fakeagent.RecordedPrompt,
			fail:    func(*world) {},
		},
	}
}

func TestABotsReplyMarksItsRowAndRingsThePhoneOnlyWhileTheUserIsElsewhereAndAFailedRunAlwaysMarksIt(t *testing.T) {
	for _, agent := range botAgents() {
		for _, flow := range phonePushFlows {
			t.Run(string(agent.harness)+"/"+flow.name, func(t *testing.T) {
				botRepliesMarkAndRing(t, agent, flow.queue, flow.quiet)
			})
		}
	}
}

func botRepliesMarkAndRing(t *testing.T, agent botAgent, queue, quiet bool) {
	w, app, cli, phone := phonePushWorldRunning(t, queue, quiet, pairHybrid, agent.harness)
	turnBotsOn(t, app)
	setSetting(t, app, "new_chat_harness", string(agent.harness))
	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	session := string(made.SessionID)
	last := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(last.TurnOwed) {
		t.Fatalf("a new bot's chat is marked before anyone wrote in it: %+v", last)
	}
	say := func(request, words string, run func(), ended func(protocol.Session) bool) protocol.Session {
		t.Helper()
		requireTalked(t, words, talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
		run()
		working := testworld.AwaitStateAfter(app, last, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		last = testworld.AwaitStateAfter(app, working, ended)
		return last
	}
	var reply string
	replies := func(words, text string) func() {
		return func() { reply = agent.answer(w, words, text) }
	}
	marked := func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
	}

	say("words-1", "pay the rent", replies("pay the rent", "Paid the rent.\nThe receipt is in your folder."), marked)
	phone.expect("waiting", reply)
	testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return len(m.Bots) == 1 && protocol.Deref(m.Bots[0].LastLine) == reply
	})

	showApp(app, true)
	watchChat(t, app, session, "screen-1", nil)
	last = testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.StateSince == last.StateSince && !protocol.Deref(s.TurnOwed) })
	phone.expectClear(app.SelectedProfile(), "s:"+session)

	say("words-2", "and the water bill?", replies("and the water bill?", "Paid as well."),
		func(s protocol.Session) bool {
			return s.State == protocol.SessionStateIdle && !protocol.Deref(s.TurnOwed)
		})
	failed := say("words-3", agent.failing, func() { agent.fail(w) },
		func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	if failed.State != protocol.SessionStateWaitingInput || !protocol.Deref(failed.TurnOwed) {
		t.Fatalf("a failed run in a bot chat on screen left it %s with owed=%v, want it marked", failed.State, protocol.Deref(failed.TurnOwed))
	}

	last = settleFromApp(app, failed)
	showChatOnHome(app)
	say("words-4", "anything else?", replies("anything else?", "Nothing else."),
		func(s protocol.Session) bool {
			return s.State == protocol.SessionStateIdle && !protocol.Deref(s.TurnOwed)
		})

	app.Send(protocol.CourierCloseMessage{Cmd: protocol.CmdCourierClose, Courier: "screen-1"})
	say("words-5", "are you sure?", replies("are you sure?", "Quite sure."), marked)
	phone.expectLoud("waiting", reply)
	watchChat(t, app, session, "screen-1", nil)
	last = testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.StateSince == last.StateSince && !protocol.Deref(s.TurnOwed) })

	showApp(app, false)
	say("words-6", "and tomorrow?", replies("and tomorrow?", "Nothing tomorrow."), marked)
	phone.expectLoud("waiting", reply)
}

func TestNoAttentionCheckJudgesABotChatThatRestsWithNoTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	resting := testworld.AwaitSession(app, string(made.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(resting.TurnOwed) {
		t.Fatalf("a new bot's chat is marked: %+v", resting)
	}
	w.advance(attentionStopWait)
	w.settle()
	if got := explainedVerdict(t, w, string(made.SessionID)); got != "" {
		t.Fatalf("an attention check judged the bot chat: %s", got)
	}
}

func TestABotsLastLineKeepsWhereItNamesEachSeedAgentAndBot(t *testing.T) {
	r, _ := askingBot(t)
	const heron, crane = "9d4e2c1a-7b3f-4e5d-8a6b-1c2d3e4f5a6b", "1f2e3d4c-5b6a-4978-8a9b-0c1d2e3f4a5b"
	says := func(request, reply string) {
		t.Helper()
		requireTalked(t, request, talkToChat(r.app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: r.bot.SessionID, Text: "what now?"}))
		r.HeadlessTask().Answer(reply)
	}
	awaitNamed := func(line string, names ...protocol.BotLineMention) {
		t.Helper()
		testworld.Await(r.app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
			return len(m.Bots) == 1 && protocol.Deref(m.Bots[0].LastLine) == line && slices.Equal(m.Bots[0].LastLineMentions, names)
		})
	}
	at := func(line, name string, kind protocol.BotLineMentionKind, id string) protocol.BotLineMention {
		return protocol.BotLineMention{At: strings.LastIndex(line, name), Kind: kind, ID: id}
	}

	const several = "The plan: I sent Heron to fix the login timeout fix, and Ledger knows."
	says("several", "The plan: I sent [Heron](attn://session/"+heron+") to fix the [**login** **timeout** fix](attn://seed/s-7k3f9m), and [Ledger](attn://bot/b-4m2k8p) [knows](https://example.com).\nThe rest.")
	awaitNamed(several,
		at(several, "Heron", protocol.BotLineMentionKindSession, heron),
		at(several, "login", protocol.BotLineMentionKindSeed, "s-7k3f9m"),
		at(several, "Ledger", protocol.BotLineMentionKindBot, "b-4m2k8p"))

	const accented = "Räksmörgås 🦐 är klar, säger Häger"
	says("accented", "- Räksmörgås 🦐 är klar, säger [Häger](attn://session/"+heron+")")
	awaitNamed(accented, at(accented, "Häger", protocol.BotLineMentionKindSession, heron))

	says("another address", "Räksmörgås 🦐 är klar, säger [Häger](attn://session/"+crane+")")
	awaitNamed(accented, at(accented, "Häger", protocol.BotLineMentionKindSession, crane))

	r.asks("")
	awaitNamed(askedFirst)
}

func TestABotsLastLineIsItsReplysFirstLineAsPlainText(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(made.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	for i, c := range []struct{ reply, line string }{
		{"**Done**: ran `round()` on [the plan](https://example.com/plan)\nThe rest.", "Done: ran round() on the plan"},
		{"\n# Rent paid\n\nThe receipt is in your folder.", "Rent paid"},
		{"- Paid the rent\n- Paid the water", "Paid the rent"},
	} {
		request := "words-" + strconv.Itoa(i)
		requireTalked(t, request, talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: made.SessionID, Text: "what now?"}))
		w.HeadlessTask().Answer(c.reply)
		testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
			return len(m.Bots) == 1 && protocol.Deref(m.Bots[0].LastLine) == c.line
		})
	}
}
