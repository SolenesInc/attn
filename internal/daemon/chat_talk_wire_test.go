package daemon_test

import (
	"encoding/json"
	"strings"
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

func TestMovingAChatsRunToTheBackgroundAnswersTheJobEachCallBecameAndWhyTheRestStayed(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app := w.App()
	session, server := workingSigmaChat(t, w, app, "run the whole suite")
	sent := protocol.SessionID(session)
	move := func(request string) protocol.ChatResultMessage {
		r := talkToChat(app, request, protocol.ChatBackgroundMessage{Cmd: protocol.CmdChatBackground, RequestID: request, SessionID: sent})
		requireTalked(t, "moving the run to the background", r)
		return r
	}

	suite := server.HoldRun(session, fakeagent.ServerToolCall{Name: "bash", Input: map[string]any{"command": "cargo test --workspace"}}, "cargo test --workspace", "")
	const stays = "the read call runs nothing that can be moved to the background"
	read := server.HoldRun(session, fakeagent.ServerToolCall{Name: "read", Input: map[string]any{"path": "Cargo.toml"}}, "", stays)
	r := move("background-1")
	if len(r.Moved) != 1 || r.Moved[0].Call != suite || len(r.Held) != 1 || r.Held[0].Call != read || r.Held[0].Reason != stays {
		t.Fatalf("the move answered moved %+v and held %+v, want %s moved and %s held because %q", r.Moved, r.Held, suite, read, stays)
	}
	jobs := server.Started(session).Jobs
	if len(jobs) != 1 || jobs[0].ID != r.Moved[0].Job || jobs[0].Call != suite || jobs[0].MovedBy == "" || jobs[0].MovedBy == "attn" {
		t.Fatalf("the chat's server holds jobs %+v, want job %s for %s moved by the user", jobs, r.Moved[0].Job, suite)
	}
}

func TestStoppingAChatsJobStopsItAsTheUserARefusedStopAnswersInItsServersWordsAndStoppingThemAllHoldsNoMail(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, _, server := chatSession(t, w, app)
	sent := protocol.SessionID(session)
	stop := func(request string, job *string) protocol.ChatResultMessage {
		return talkToChat(app, request, protocol.ChatJobStopMessage{Cmd: protocol.CmdChatJobStop, RequestID: request, SessionID: sent, Job: job})
	}
	ended := func(job string) fakeagent.ServerJob {
		t.Helper()
		for _, held := range server.Started(session).Jobs {
			if held.ID == job {
				return held
			}
		}
		t.Fatalf("the chat's server holds no job %s", job)
		return fakeagent.ServerJob{}
	}
	devServer := server.StartJob(session, fakeagent.ServerJob{Title: "bun run dev"})
	watcher := server.StartJob(session, fakeagent.ServerJob{Title: "cargo watch"})
	search := server.StartJob(session, fakeagent.ServerJob{By: "agy", Kind: "agent", Title: "search the docs"})

	requireTalked(t, "stopping a job", stop("stop-job-1", &devServer))
	if got := ended(devServer); got.Ended != "stopped" || got.StoppedBy == "" || got.StoppedBy == "attn" {
		t.Fatalf("the stopped job is %+v, want it stopped by the user", got)
	}
	if r := stop("stop-job-2", &devServer); r.Success || protocol.Deref(r.Error) != "job "+devServer+" already ended: stopped" {
		t.Fatalf("stopping a job that ended answered %+v, want the server's words for it", r)
	}
	if r := stop("stop-job-3", &search); r.Success || !strings.Contains(protocol.Deref(r.Error), "agy cannot stop one job alone") {
		t.Fatalf("stopping one job of a harness that stops only all of them answered %+v, want the server's words for it", r)
	}
	if got := ended(watcher); got.Ended != "" {
		t.Fatalf("a job nobody stopped is %+v, want it working", got)
	}

	requireTalked(t, "stopping every job of the idle chat", stop("stop-all-1", nil))
	server.AwaitInterrupted(session)
	for _, job := range []string{watcher, search} {
		if got := ended(job); got.Ended != "stopped" || got.StoppedBy == "" || got.StoppedBy == "attn" {
			t.Fatalf("after stopping them all job %s is %+v, want it stopped by the user", job, got)
		}
	}
	sendAgentMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.")
	if got := server.Prompted(session); got.Author != "attn" || !strings.Contains(got.Text, cliInboxDoorbell) {
		t.Fatalf("after its jobs were stopped the chat took %+v, want attn's doorbell at once", got)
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
