package daemon_test

import (
	"encoding/json"
	"strconv"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func talkToChat(app *testworld.Peer, request string, msg any) protocol.ChatResultMessage {
	app.T.Helper()
	return testworld.Request(app, msg, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request })
}

func requireTalked(t *testing.T, what string, r protocol.ChatResultMessage) {
	t.Helper()
	if !r.Success {
		t.Fatalf("%s: %s", what, protocol.Deref(r.Error))
	}
}

func TestWordsSentTwiceUnderOneRequestReachTheChatOnceAndWordsSentWhileItWorksGoToItsRun(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session := fake.idle(t, w, app)
			sent := protocol.SessionID(session)

			held, release := fake.held(t)
			words := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: held}
			requireTalked(t, "the first send", talkToChat(app, "words-1", words))
			if got := fake.prompted(t, w, session); got != words.Text {
				t.Fatalf("the chat got %q, want the user's words", got)
			}
			requireTalked(t, "the same send again", talkToChat(app, "words-1", words))
			if got := fake.taken(w, session); got != 1 {
				t.Fatalf("a send made twice under one request reached the chat %d times, want once", got)
			}
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

			steer := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "only the payment step"}
			requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", steer))
			fake.steered(t, w, session, steer.Text, release)
		})
	}
}

func TestStopEndsTheChatsRunAndItsRowNamesTheStopWithTheWordsThatWaitedAndContinueRunsItAgain(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session := fake.idle(t, w, app)
			sent := protocol.SessionID(session)
			held, _ := fake.held(t)
			requireTalked(t, "the first send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: held}))
			fake.prompted(t, w, session)
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			waiting := "only the payment step"
			requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: waiting}))
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.next()

			stopping := len(app.Log())
			requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
			fake.stopped(t, w, session)
			request, withdrawn := stopOf(t, screen.awaitRow(func(r chatRow) bool { return r.Kind == "interrupted" || r.Event == "interrupted" }))
			if request != "stop-1" || len(withdrawn) != 1 || withdrawn[0] != waiting {
				t.Fatalf("the chat's stop row names request %q and the words %q, want stop-1 and the words that waited", request, withdrawn)
			}
			testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

			continuing := len(app.Log())
			requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: sent}))
			fake.continued(t, w, session)
			testworld.AwaitSessionSince(app, continuing, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

			if r := talkToChat(app, "continue-2", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-2", SessionID: sent}); r.Success || protocol.Deref(r.Error) == "" {
				t.Fatalf("continuing a chat that was just continued answered %+v, want a refusal", r)
			}
		})
	}
}

func stopOf(t *testing.T, row chatRow) (string, []string) {
	t.Helper()
	if row.Tag == "entry" {
		if err := json.Unmarshal(row.Of.Data, &row); err != nil {
			t.Fatalf("the stop row holds %s: %v", row.Of.Data, err)
		}
	}
	var texts []string
	for _, w := range row.Withdrawn {
		texts = append(texts, w.Text)
	}
	return row.RequestID, texts
}

func TestTheModelLastPickedInAChatStartsTheNextChatOfItsHarnessAndCrewKeepsTheDefaults(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	session := acpChatFake(fakeagent.Claude).idle(t, w, app)
	for _, member := range []string{"ash", "rowan"} {
		if _, err := cli.CrewCreate(member, string(fakeagent.Claude)); err != nil {
			t.Fatal(err)
		}
		setCrew(t, cli, member, protocol.CrewSetMessage{Kind: protocol.Ptr(protocol.SessionKindChat)})
	}
	asked := 0
	runsOn := func(step, id, model, effort string) {
		t.Helper()
		asked++
		chatTurn(t, app, id, "model-check-"+strconv.Itoa(asked), "model")
		rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(id)}).Rows
		if got, want := rows[len(rows)-1].Text, "on "+model+" at "+effort; got != want {
			t.Fatalf("%s: the chat answers %q, want %q", step, got, want)
		}
	}
	newChat := func(name string, opts ...func(*protocol.SpawnSessionMessage)) string {
		id := w.Spawn(app, fakeagent.Claude, w.Path(name), append([]func(*protocol.SpawnSessionMessage){inChat}, opts...)...)
		testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		return id
	}
	crewRunsOn := func(step, member, model, effort string) {
		t.Helper()
		started, err := cli.CrewStart(member, "", "")
		if err != nil {
			t.Fatal(err)
		}
		id := string(started.SessionID)
		testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		runsOn(step, id, model, effort)
	}

	runsOn("a chat with no pick and no default", session, "default", "default")
	setSetting(t, app, "default_terminal_model_claude", "opus")
	runsOn("a chat with no pick and a terminal default", newChat("default"), "default", "default")
	setSetting(t, app, "default_terminal_model_claude", "")

	requireTalked(t, "pick haiku at high", pickModel(t, app, session, "model-1", "haiku", "high"))
	runsOn("the chat that picked", session, "haiku", "high")
	runsOn("a chat after the pick, with no default", newChat("next"), "haiku", "high")
	crewRunsOn("a crew member after the pick, with no default", "ash", "default", "default")

	if r := pickModel(t, app, session, "model-2", "sonnet", ""); r.Success {
		t.Fatalf("a model the agent does not offer was picked: %+v", r)
	}
	runsOn("a chat after a refused pick", newChat("refused"), "haiku", "high")

	named := newChat("named", func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr("opus") })
	runsOn("a chat that names its model", named, "opus", "default")
	requireTalked(t, "pick opus at low", pickModel(t, app, named, "model-3", "opus", "low"))
	setSetting(t, app, "default_terminal_model_claude", "haiku")
	runsOn("a chat after a pick, with a terminal default", newChat("after"), "opus", "low")
	crewRunsOn("a crew member with a terminal default", "rowan", "default", "default")
}
