package daemon_test

import (
	"encoding/json"
	"slices"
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

func TestWordsSentTwiceUnderOneRequestReachTheChatOnceAndWordsSentWhileItWorksSteerTheRun(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, conversation, server := chatSession(t, w, app)
	sent := protocol.SessionID(session)

	words := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "find the flaky checkout test"}
	requireTalked(t, "the first send", talkToChat(app, "words-1", words))
	prompted := server.Prompted(conversation)
	if prompted.Text != words.Text || prompted.AuthorID == "" || prompted.AuthorID == "attn" {
		t.Fatalf("the chat got %q from %q, want the user's words", prompted.Text, prompted.AuthorID)
	}
	requireTalked(t, "the same send again", talkToChat(app, "words-1", words))
	if got := server.Submissions(conversation); got != 1 {
		t.Fatalf("a send made twice under one request reached the chat %d times, want once", got)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	steer := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "only the payment step"}
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", steer))
	if got := server.Prompted(conversation); got.Text != steer.Text || !got.Steer {
		t.Fatalf("words sent while the chat worked reached it as %+v, want them steering the run", got)
	}
}

func TestStopEndsTheChatsRunAndItsRowNamesTheStopWithTheWordsThatWaitedAndContinueRunsItAgain(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	sent := protocol.SessionID(session)
	waiting := "only the payment step"
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: waiting}))
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()

	stopped := talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent})
	requireTalked(t, "stop", stopped)
	if !slices.Equal(stopped.Withdrawn, []string{waiting}) {
		t.Fatalf("the stop answered %q, want the words that waited for the run", stopped.Withdrawn)
	}
	server.AwaitInterrupted(session)
	row := screen.awaitRow(func(r chatRow) bool { return r.Kind == "sigma.interrupted" })
	var stop struct {
		RequestID string `json:"requestId"`
		Withdrawn []struct {
			Text string `json:"text"`
		} `json:"withdrawn"`
	}
	if err := json.Unmarshal(row.Of.Data, &stop); err != nil || stop.RequestID != "stop-1" || len(stop.Withdrawn) != 1 || stop.Withdrawn[0].Text != waiting {
		t.Fatalf("the chat's interrupted row holds %s, want the stop's request and the words that waited", row.Of.Data)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: sent}))
	if got := server.Started(session).Continued; got != 1 {
		t.Fatalf("the chat was continued %d times, want once", got)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	if r := talkToChat(app, "continue-2", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-2", SessionID: sent}); r.Success || protocol.Deref(r.Error) == "" {
		t.Fatalf("continuing a chat that works answered %+v, want its server's refusal", r)
	}
}

func TestAStopOnASigmaWhoseInterruptedRowNamesNoStopAnswersTheUsersWordsThatWaited(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	server.WriteOldInterruptRows(session)
	sent := protocol.SessionID(session)
	waiting := "only the payment step"
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: waiting}))
	server.QueueFromTile(session, "and the cart")
	if steer := sendPeerMessage(t, cli, "lead", session, "New code logs through slog.", "steer"); steer.Status != protocol.AgentMsgStatusSteered {
		t.Fatalf("a steer to a working Sigma = %+v, want steered", steer)
	}

	stopped := talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent})
	requireTalked(t, "stop", stopped)
	if !slices.Equal(stopped.Withdrawn, []string{waiting}) {
		t.Fatalf("the stop answered %q, want only the user's words that waited for the run", stopped.Withdrawn)
	}
}

func TestAnApprovalCountsItsFirstAnswerEitherWay(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, server := workingSigmaChat(t, w, app, "deploy the shop")
	sent := protocol.SessionID(session)
	approve := func(request, approval string, allow bool) protocol.ChatResultMessage {
		return talkToChat(app, request, protocol.ChatApproveMessage{Cmd: protocol.CmdChatApprove, RequestID: request, SessionID: sent, Approval: approval, Allow: allow})
	}

	first := server.AskApproval(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if r := approve("allow-1", first, true); !r.Success || !protocol.Deref(r.Accepted) {
		t.Fatalf("the first answer to %s: %+v, want it accepted", first, r)
	}
	if r := approve("allow-1", first, true); !r.Success || protocol.Deref(r.Accepted) {
		t.Fatalf("the same answer sent again: %+v, want it not accepted", r)
	}
	if r := approve("deny-late", first, false); !r.Success || protocol.Deref(r.Accepted) {
		t.Fatalf("a later answer the other way: %+v, want it not accepted", r)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	second := server.AskApproval(session)
	if r := approve("deny-2", second, false); !r.Success || !protocol.Deref(r.Accepted) {
		t.Fatalf("denying %s: %+v, want it accepted", second, r)
	}
	answers := server.Started(session).Answers
	want := []fakeagent.ServerAnswer{{Approval: first, Allow: true}, {Approval: second, Allow: false}}
	if len(answers) != len(want) || answers[0].Approval != want[0].Approval || !answers[0].Allow || answers[1].Approval != want[1].Approval || answers[1].Allow {
		t.Fatalf("the server counted answers %+v, want %+v", answers, want)
	}
	if answers[0].Author == "" || answers[0].Author == "attn" {
		t.Fatalf("the approval was answered by %q, want the user", answers[0].Author)
	}
}

func TestTheModelLastPickedInAChatStartsTheNextChatOfItsHarnessAndCrewKeepsTheDefaults(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Sigma)
	app := w.App()
	cli := w.Client()
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	for _, member := range []string{"ash", "rowan"} {
		if _, err := cli.CrewCreate(member, "sigma"); err != nil {
			t.Fatal(err)
		}
	}
	choose := func(request, session, model, effort string) protocol.ChatResultMessage {
		return talkToChat(app, request, protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: request, SessionID: protocol.SessionID(session), Model: model, Effort: protocol.Ptr(effort)})
	}
	startsOn := func(step, id, provider, model, effort string) {
		t.Helper()
		if got := server.Started(id); got.Provider != provider || got.Model != model || got.Effort != effort {
			t.Fatalf("%s: the chat asks %q/%q at %q, want %q/%q at %q", step, got.Provider, got.Model, got.Effort, provider, model, effort)
		}
	}
	newChat := func(name string, opts ...func(*protocol.SpawnSessionMessage)) string {
		return w.Spawn(app, fakeagent.Sigma, w.Path(name), opts...)
	}
	crewStartsOn := func(step, member, provider, model, effort string) {
		t.Helper()
		started, err := cli.CrewStart(member, "", "")
		if err != nil {
			t.Fatal(err)
		}
		startsOn(step, string(started.SessionID), provider, model, effort)
	}

	startsOn("a chat with no pick and no default", session, "", "", "")
	setSetting(t, app, "default_model_sigma", "openai/gpt-image")
	startsOn("a chat with no pick", newChat("default"), "openai", "gpt-image", "")
	setSetting(t, app, "default_model_sigma", "")

	requireTalked(t, "choose openai/gpt-5.5", choose("model-1", session, "openai/gpt-5.5", "high"))
	startsOn("the chat that chose", session, "openai", "gpt-5.5", "high")
	startsOn("a chat after the pick, with no default", newChat("next"), "openai", "gpt-5.5", "high")
	crewStartsOn("a crew member after the pick, with no default", "ash", "", "", "")

	if r := choose("model-2", session, "nobody/else", ""); r.Success {
		t.Fatalf("a model of a provider the server lacks was chosen: %+v", r)
	}
	startsOn("a chat after a refused pick", newChat("refused"), "openai", "gpt-5.5", "high")

	claude := newChat("claude", func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr("claude/opus") })
	startsOn("a chat that names its model", claude, "claude", "opus", "")
	requireTalked(t, "choose claude/opus", choose("model-3", claude, "claude/opus", "low"))
	setSetting(t, app, "default_model_sigma", "openai/gpt-image")
	startsOn("a chat after a pick on another provider, with a default", newChat("after"), "claude", "opus", "low")
	crewStartsOn("a crew member on the harness default", "rowan", "openai", "gpt-image", "")
}

func TestAChatSwitchesToAModelItsServerTakesButDoesNotListAndTheNextChatStartsOnIt(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")

	typed := protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "typed", SessionID: protocol.SessionID(session), Model: "claude/default", Effort: protocol.Ptr("high")}
	requireTalked(t, "choose claude/default, which the server takes but does not list", talkToChat(app, "typed", typed))
	if got := server.Started(session); got.Provider != "claude" || got.Model != "default" || got.Effort != "high" {
		t.Fatalf("the chat asks %s/%s at %q, want claude/default at high", got.Provider, got.Model, got.Effort)
	}
	if got := server.Started(w.Spawn(app, fakeagent.Sigma, w.Path("next"))); got.Provider != "claude" || got.Model != "default" || got.Effort != "high" {
		t.Fatalf("the next chat asks %s/%s at %q, want the typed claude/default at high", got.Provider, got.Model, got.Effort)
	}
}

func TestAChatOnAModelItsServerDoesNotListChangesOnlyItsEffortAndKeepsTheModel(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	requireTalked(t, "choose claude/default", talkToChat(app, "typed", protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "typed", SessionID: protocol.SessionID(session), Model: "claude/default", Effort: protocol.Ptr("high")}))

	effortOnly := protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "effort", SessionID: protocol.SessionID(session), Effort: protocol.Ptr("low")}
	requireTalked(t, "change only the effort", talkToChat(app, "effort", effortOnly))
	if got := server.Started(session); got.Provider != "claude" || got.Model != "default" || got.Effort != "low" {
		t.Fatalf("the chat asks %s/%s at %q, want claude/default at low", got.Provider, got.Model, got.Effort)
	}
	if got := server.Started(w.Spawn(app, fakeagent.Sigma, w.Path("next"))); got.Provider != "claude" || got.Model != "default" || got.Effort != "low" {
		t.Fatalf("the next chat asks %s/%s at %q, want claude/default at low", got.Provider, got.Model, got.Effort)
	}
}
