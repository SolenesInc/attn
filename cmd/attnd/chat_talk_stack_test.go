package main_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestEachWayOfTalkingToAChatReachesItsSigmaOnAnOutpost(t *testing.T) {
	pair := sigmaOutpostPair(t)
	app := pair.App
	session, server := outpostSigmaAtWork(t, pair)
	sent := protocol.SessionID(session)
	talk := func(what, request string, msg any) protocol.ChatResultMessage {
		t.Helper()
		r := testworld.Request(app, msg, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request })
		if !r.Success {
			t.Fatalf("%s on the outpost: %s", what, protocol.Deref(r.Error))
		}
		return r
	}

	words := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "only the payment step"}
	talk("send", "words-1", words)
	talk("the same send again", "words-1", words)
	if got := server.Prompted(session); got.Text != words.Text || !got.Steer {
		t.Fatalf("the outpost's Sigma took %+v, want the words steering its run", got)
	}
	if got := server.Submissions(session); got != 2 {
		t.Fatalf("the outpost's Sigma took %d inputs after the launch's prompt and one send made twice, want 2", got)
	}

	approval := server.AskApproval(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if r := talk("approve", "allow-1", protocol.ChatApproveMessage{Cmd: protocol.CmdChatApprove, RequestID: "allow-1", SessionID: sent, Approval: approval, Allow: true}); !protocol.Deref(r.Accepted) {
		t.Fatalf("the answer to %s on the outpost was not accepted", approval)
	}

	talk("choose a model", "model-1", protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-1", SessionID: sent, Model: "openai/gpt-5.5", Effort: protocol.Ptr("low")})
	if got := server.Started(session); got.Provider != "openai" || got.Model != "gpt-5.5" || got.Effort != "low" || len(got.Answers) != 1 {
		t.Fatalf("the outpost's chat is %+v, want openai/gpt-5.5 at low with one answer", got)
	}

	talk("stop", "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent})
	server.AwaitInterrupted(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	talk("continue", "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: sent})
	if got := server.Started(session).Continued; got != 1 {
		t.Fatalf("the outpost's chat was continued %d times, want once", got)
	}
	requireNoHomeSigmaServer(t, pair)
}

func TestAChatStartedOnAnOutpostWithNoModelNamedStartsOnItsLastPickAndNoSigmaAtTheHome(t *testing.T) {
	pair := sigmaOutpostPair(t)
	setSetting(t, pair.App, "default_model_sigma", "openai/gpt-image")
	first, server := outpostSigmaAtWork(t, pair)
	startsOn := func(step, id, model, effort string) {
		t.Helper()
		if got := server.Started(id); got.Provider != "openai" || got.Model != model || got.Effort != effort {
			t.Fatalf("%s: the outpost's chat asks %s/%s at %q, want openai/%s at %q", step, got.Provider, got.Model, got.Effort, model, effort)
		}
		requireNoHomeSigmaServer(t, pair)
	}
	startsOn("a chat with no pick yet", first, "gpt-image", "")

	r := testworld.Request(pair.App, protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-1", SessionID: protocol.SessionID(first), Model: "openai/gpt-5.5", Effort: protocol.Ptr("low"), Provider: protocol.Ptr("openai")},
		protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "model-1" })
	if !r.Success {
		t.Fatalf("choose a model on the outpost: %s", protocol.Deref(r.Error))
	}
	next := pair.Home.Spawn(pair.App, fakeagent.Sigma, pair.Outpost.Path("next"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	startsOn("the next chat", next, "gpt-5.5", "low")
}
