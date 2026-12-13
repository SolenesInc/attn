package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestEachWayOfTalkingToAChatReachesItsAgentOnAnOutpostAndTheNextChatStartsOnTheLastPick(t *testing.T) {
	t.Parallel()
	pair := acpChatOutpostPair(t)
	app := pair.App
	setSetting(t, app, "default_model_claude-chat", "opus")
	onOutpost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }
	answered := func(what, id, want string) {
		t.Helper()
		testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		raw, failure := testworld.ChatRows(app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(id)})
		if failure != "" {
			t.Fatalf("%s: chat_rows for the chat on the outpost failed: %s", what, failure)
		}
		if !strings.Contains(string(raw), want) {
			t.Fatalf("%s: the chat on the outpost reads %s, want %q", what, raw, want)
		}
	}
	session := pair.Home.Spawn(app, fakeagent.ClaudeChat, pair.Outpost.Path("agent"), onOutpost, func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr("model") })
	answered("a chat with no pick yet", session, "on opus at default")
	pair.Outpost.AwaitACPRead(acpPrompt)
	sent := protocol.SessionID(session)
	talk := func(what, request string, msg any) {
		t.Helper()
		r := testworld.Request(app, msg, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request })
		if !r.Success {
			t.Fatalf("%s on the outpost: %s", what, protocol.Deref(r.Error))
		}
	}

	held, _ := acpGate(t)
	words := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: held}
	talk("send", "words-1", words)
	talk("the same send again", "words-1", words)
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; got != held {
		t.Fatalf("the outpost's agent took %q, want the words sent", got)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if got := pair.Outpost.ACPReadCount(acpPrompt); got != 2 {
		t.Fatalf("the outpost's agent took %d prompts after the launch's prompt and one send made twice, want 2", got)
	}

	stopping := len(app.Log())
	talk("stop", "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent})
	pair.Outpost.AwaitACPRead(acpCancel)
	testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	talk("continue", "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: sent})
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; !strings.HasPrefix(got, "The user stopped your last turn.") {
		t.Fatalf("continuing the chat on the outpost sent %q, want it told the user stopped its last turn", got)
	}

	talk("choose a model", "model-1", protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-1", SessionID: sent, Model: "haiku", Effort: protocol.Ptr("low")})
	next := pair.Home.Spawn(app, fakeagent.ClaudeChat, pair.Outpost.Path("next"), onOutpost, func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr("model") })
	answered("the next chat", next, "on haiku at low")
}

const acpCancel = "session/cancel"
