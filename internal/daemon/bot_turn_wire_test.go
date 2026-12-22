package daemon_test

import (
	"encoding/json"
	"path/filepath"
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

func TestABotChatThatOwesATurnIsNeverInTheQueue(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	setSetting(t, app, "surfaces_enabled", "true")
	setSetting(t, app, "queue_mode_enabled", "true")
	spawned, _, _ := w.RequestSpawn(app, fakeagent.Claude, w.Path("shop"))
	ordinary := spawned.ID
	if err := cli.UpdateState(protocol.TerminalID(w.Terminal(string(ordinary))), protocol.StateWaitingInput); err != nil {
		t.Fatalf("the ordinary agent waits for input: %v", err)
	}
	testworld.AwaitSession(app, string(ordinary), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })

	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	session := string(made.SessionID)
	mustProfileRequest(app, protocol.DesktopShowSessionMessage{Cmd: protocol.CmdDesktopShowSession, RequestID: "show-bot", SessionID: made.SessionID}, "show-bot")
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: made.SessionID, Text: "pay the rent"}))
	w.HeadlessTask().Answer("Paid the rent.")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
	})

	folder := w.Path("turns")
	view := filepath.Join(folder, "view.md")
	writeViewFolder(t, folder, map[string]string{"view.md": sessionsView})
	if _, err := cli.OpenMarkdown(view, ordinary); err != nil {
		t.Fatalf("open: %v", err)
	}
	turns := func(v *protocol.ViewDocument) []string {
		var set struct {
			Turns []struct {
				ID string `json:"id"`
			} `json:"turns"`
		}
		_ = json.Unmarshal([]byte(viewValues(v)["sessions"]), &set)
		var ids []string
		for _, row := range set.Turns {
			ids = append(ids, row.ID)
		}
		return ids
	}
	shown := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool { return len(turns(v)) > 0 })
	if got := turns(shown.View); !slices.Equal(got, []string{string(ordinary)}) {
		t.Fatalf("the queue's turns are %v, want only the ordinary agent %s and never the bot chat %s", got, ordinary, session)
	}

	mark := len(app.Log())
	setSetting(t, app, "bots_enabled", "false")
	afterOff := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
		return slices.Contains(turns(v), session)
	})
	if got := turns(afterOff.View); !slices.Contains(got, string(ordinary)) || !slices.Contains(got, session) {
		t.Fatalf("with bots_enabled off, the queue's turns are %v, want both %s and %s", got, ordinary, session)
	}

	mark = len(app.Log())
	setSetting(t, app, "bots_enabled", "true")
	afterOn := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
		return !slices.Contains(turns(v), session)
	})
	if got := turns(afterOn.View); !slices.Equal(got, []string{string(ordinary)}) {
		t.Fatalf("with bots_enabled back on, the queue's turns are %v, want only %s", got, ordinary)
	}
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
