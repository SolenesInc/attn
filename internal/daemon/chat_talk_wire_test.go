package daemon_test

import (
	"encoding/json"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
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
		t.Fatalf("%s: %s", what, testworld.Refusal(r))
	}
}

func TestWordsSentTwiceUnderOneRequestReachTheChatOnceAndWordsSentWhileItWorksJoinItsRunUnlessAskedToWait(t *testing.T) {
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

			later := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "then update the docs", AfterTurn: protocol.Ptr(true)}
			requireTalked(t, "a send that waits for the run", talkToChat(app, "words-2", later))
			steer := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-3", SessionID: sent, Text: "only the payment step"}
			requireTalked(t, "a send while the chat works", talkToChat(app, "words-3", steer))
			fake.steered(t, w, session, steer.Text, release)
			fake.queued(t, w, session, later.Text)
			var said []string
			for _, row := range idleRows(t, app, session, 0) {
				if row.Tag == "user" {
					said = append(said, row.Text)
				}
			}
			if want := []string{words.Text, steer.Text, later.Text}; !slices.Equal(said, want) {
				t.Fatalf("the chat shows the user's words as %q, want %q: each where the agent took it", said, want)
			}
		})
	}
}

func TestWordsSentBeforeAChatsRunOpensReachItBeforeWordsSentOnceItWorks(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session := fake.idle(t, w, app)
			say := func(request, words string) {
				t.Helper()
				requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
			}
			held, _ := fake.held(t)
			const second, third = "only the payment step", "and skip the docs"
			opening := w.PauseAt(fake.committing)
			say("words-1", held)
			opening.Await()
			say("words-2", second)
			opening.Release()
			if got := fake.prompted(t, w, session); got != held {
				t.Fatalf("the chat's agent first got %q, want the words sent first", got)
			}
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			say("words-3", third)
			for _, want := range []string{second, third} {
				if got := fake.readsSteer(w); got != want {
					t.Fatalf("the working agent read %q, want %q: the user's words in the order they were sent", got, want)
				}
			}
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
			requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: waiting, AfterTurn: protocol.Ptr(true)}))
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

			if r := talkToChat(app, "continue-2", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-2", SessionID: sent}); r.Success || testworld.Refusal(r) == "" {
				t.Fatalf("continuing a chat that was just continued answered %+v, want a refusal", r)
			}
		})
	}
}

func TestStopCancelsTheRunOfAnAgentThatHasNotAnsweredASteerAndGivesTheSteerBack(t *testing.T) {
	w, app, session, _ := acpChatHeldBy(t, "mute")
	sent := protocol.SessionID(session)
	const steer = "only the payment step"
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: steer}))
	w.AwaitACPRead(acpSteer)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	stopping := len(app.Log())
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
	w.AwaitACPRead(acpCancel)
	if _, withdrawn := stopOf(t, screen.awaitRow(func(r chatRow) bool { return r.Kind == "interrupted" || r.Event == "interrupted" })); !slices.Equal(withdrawn, []string{steer}) {
		t.Fatalf("the chat's stop row gives back %q, want the steer the agent had not answered", withdrawn)
	}
	testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if got := w.ACPReadCount(acpPrompt); got != 1 {
		t.Fatalf("the stopped chat took %d prompts, want its first alone", got)
	}
}

func TestWordsAnOpenCodeChatRefusesBeforeItsRunStartsReachTheRunInOrderOnceItAnswers(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	fake := acpChatFake(fakeagent.OpenCode)
	session := fake.idle(t, w, app)
	held, _ := fake.held(t)
	opening := w.PauseAt(fake.committing)
	sendToChat(t, app, session, "words-1", strings.Replace(held, "gate", "waking", 1))
	opening.Await()
	const second, third = "only the payment step", "and skip the docs"
	sendToChat(t, app, session, "words-2", second)
	opening.Release()
	fake.prompted(t, w, session)
	if got := fake.readsSteer(w); got != second {
		t.Fatalf("the starting run was steered with %q, want %q", got, second)
	}
	if got := fake.readsSteer(w); got != second {
		t.Fatalf("once it answered, the run was steered with %q, want the words it had refused, %q", got, second)
	}
	sendToChat(t, app, session, "words-3", third)
	if got := fake.readsSteer(w); got != third {
		t.Fatalf("after the words it had refused the run was steered with %q, want %q", got, third)
	}
}

func TestStopGivesBackASteerClaudeHasNotTaken(t *testing.T) {
	fake := claudeChatFake()
	w := newWorld(t, fake.harness)
	app := w.App()
	session := fake.idle(t, w, app)
	sent := protocol.SessionID(session)
	requireTalked(t, "the first send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "hold on"}))
	fake.prompted(t, w, session)
	const steer = "only the payment step"
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: steer}))
	w.AwaitClaudeWaiting()
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	stopping := len(app.Log())
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
	if _, withdrawn := stopOf(t, screen.awaitRow(func(r chatRow) bool { return r.Kind == "interrupted" || r.Event == "interrupted" })); !slices.Equal(withdrawn, []string{steer}) {
		t.Fatalf("the chat's stop row gives back %q, want the steer Claude had not taken", withdrawn)
	}
	testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	requireTalked(t, "the user's next words", talkToChat(app, "words-3", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-3", SessionID: sent, Text: "start over"}))
	if got := fake.prompted(t, w, session); got != "start over" {
		t.Fatalf("after the stop Claude took %q, want only the user's next words", got)
	}
}

func TestStopCancelsARunThatTookASteerAndGivesNothingBack(t *testing.T) {
	w, app, session, _ := workingACPChat(t)
	sent := protocol.SessionID(session)
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "only the payment step"}))
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "user" && r.Text == "only the payment step" })
	stopping := len(app.Log())
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
	w.AwaitACPRead(acpCancel)
	if _, withdrawn := stopOf(t, screen.awaitRow(func(r chatRow) bool { return r.Kind == "interrupted" || r.Event == "interrupted" })); len(withdrawn) != 0 {
		t.Fatalf("the chat's stop row gives back %q, want nothing: the agent had taken the steer", withdrawn)
	}
	testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if got := w.ACPReadCount(acpPrompt); got != 1 {
		t.Fatalf("the stopped chat took %d prompts, want its first alone", got)
	}
}

func TestASteerPiDropsAtTheStopReachesItWithTheNextWords(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	fake := acpChatFake(fakeagent.Pi)
	session := fake.idle(t, w, app)
	sent := protocol.SessionID(session)
	held, _ := fake.held(t)
	held = strings.Replace(held, "gate", "chatty", 1)
	requireTalked(t, "the first send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: held}))
	fake.prompted(t, w, session)
	const steer = "only the payment step"
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: steer}))
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "still at the gate" })
	stopping := len(app.Log())
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
	testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	for _, turn := range []struct {
		words string
		want  []string
	}{{"start over", []string{steer, "start over"}}, {"and again", []string{"and again"}}} {
		mark := sendToChat(t, app, session, turn.words, turn.words)
		if got := w.AwaitACPRead(acpPrompt).Blocks; !slices.Equal(got, turn.want) {
			t.Fatalf("after the stop Pi took %q, want %q", got, turn.want)
		}
		turnEnded(app, session, mark)
	}
}

func TestAnAgentThatLeavesASteerToAttnTakesItAfterItsRun(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	fake := acpChatFake(fakeagent.Codex)
	session := fake.idle(t, w, app)
	sent := protocol.SessionID(session)
	held, release := fake.held(t)
	requireTalked(t, "the first send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: strings.Replace(held, "gate", "deaf", 1)}))
	fake.prompted(t, w, session)
	watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	const steer = "only the payment step"
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: steer}))
	if got := w.AwaitACPRead(acpSteer).Text; got != steer {
		t.Fatalf("the working agent was steered with %q, want the user's words", got)
	}
	release()
	fake.queued(t, w, session, steer)
	if got := w.ACPReadCount(acpSteer); got != 1 {
		t.Fatalf("the agent that left the steer to attn was steered %d times, want once", got)
	}
}

func TestAChatWhoseAgentSaysItTookASteerOnlyAfterItsRunShowsTheWordsAndTakesTheNext(t *testing.T) {
	w, app, session, release := acpChatHeldBy(t, "belated")
	sent := protocol.SessionID(session)
	const steer = "only the payment step"
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: steer}))
	w.AwaitACPRead(acpSteer)
	release()
	var said []string
	for _, row := range idleRows(t, app, session, 0) {
		if row.Tag == "user" {
			said = append(said, row.Text)
		}
	}
	if len(said) != 2 || said[1] != steer {
		t.Fatalf("the chat shows the user's words as %q, want the steer after the words that began the run", said)
	}
	requireTalked(t, "the user's next words", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "start over"}))
	if got := w.AwaitACPRead(acpPrompt).Text; got != "start over" {
		t.Fatalf("after the late steer the agent took %q, want only the user's next words", got)
	}
}

func TestASecondPromptJoinsAgysRunningTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Agy)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Agy, fakeagent.AgyHolds)
	w.AwaitACPRead(acpPrompt)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	mark := len(app.Log())
	const steer = "only the payment step"
	requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: steer}))
	if got := w.AwaitACPRead(acpPrompt).Text; got != steer {
		t.Fatalf("agy's turn was given %q, want the user's words", got)
	}
	if got, want := rowTexts(idleRows(t, app, session, mark)), []string{"user: " + fakeagent.AgyHolds, "user: " + steer, "assistant: you added: " + steer}; !slices.Equal(got, want) {
		t.Fatalf("the chat holds %q, want one run with both prompts %q", got, want)
	}
}

// answerTo sends words to a chat and returns the text of the first assistant row after them, read off a screen.
func answerTo(t *testing.T, app *testworld.Peer, session, request, words string) string {
	t.Helper()
	screen := watchChat(t, app, session, "answer-"+request, nil)
	screen.next()
	before := len(screen.rows)
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
	for {
		sent := false
		for _, r := range screen.rows[before:] {
			switch {
			case r.Tag == "user" && r.Text == words:
				sent = true
			case sent && r.Tag == "assistant":
				return r.Text
			}
		}
		screen.ack(screen.n)
		screen.next()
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

func TestAPickInAChatChangesThatChatAloneAndNoTerminalDefaultReachesAChat(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) { task.Answer("ready") })
	session := claudeChatFake().idle(t, w, app)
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
		if got, want := answerTo(t, app, id, "model-check-"+strconv.Itoa(asked), "model"), "on "+model+" at "+effort; got != want {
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

	runsOn("a chat with no pick and no default", session, fakeagent.ClaudeDefaultModel, "default")
	setSetting(t, app, "default_terminal_model_claude", "claude-sonnet-fake")
	runsOn("a chat with no pick and a terminal default", newChat("default"), fakeagent.ClaudeDefaultModel, "default")
	setSetting(t, app, "default_terminal_model_claude", "")

	requireTalked(t, "pick sonnet at high", pickModel(t, app, session, "model-1", "claude-sonnet-fake", "high"))
	runsOn("the chat that picked", session, "claude-sonnet-fake", "high")
	runsOn("a chat after the pick", newChat("next"), fakeagent.ClaudeDefaultModel, "default")
	crewRunsOn("a crew member after the pick, with no default", "ash", fakeagent.ClaudeDefaultModel, "default")

	if r := pickModel(t, app, session, "model-2", "sonnet", ""); r.Success {
		t.Fatalf("a model the agent does not offer was picked: %+v", r)
	}
	runsOn("a chat after a refused pick", newChat("refused"), fakeagent.ClaudeDefaultModel, "default")

	named := newChat("named", func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr("claude-opus-fake") })
	runsOn("a chat that names its model", named, "claude-opus-fake", "default")
	requireTalked(t, "pick opus at low", pickModel(t, app, named, "model-3", "claude-opus-fake", "low"))
	setSetting(t, app, "default_terminal_model_claude", "claude-haiku-fake")
	runsOn("a chat after a pick, with a terminal default", newChat("after"), fakeagent.ClaudeDefaultModel, "default")
	crewRunsOn("a crew member with a terminal default", "rowan", fakeagent.ClaudeDefaultModel, "default")
}

func TestAChatSendInFlightWhenTheClientSwitchesProfileStillReachesTheChat(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	homeID := app.SelectedProfile()
	side := createProfile(app, "Side")
	observer := w.AppOn(homeID)
	session := idleChat(t, w, app)
	screen := watchChat(t, observer, session, "obs", nil)
	screen.next()

	delivering := w.PauseAt(pausepoint.SessionInputDelivering)
	handed := w.PassesOf(pausepoint.SessionInputHanded)
	sending := len(observer.Log())
	app.Send(protocol.ChatSendMessage{
		Cmd:       protocol.CmdChatSend,
		RequestID: "send-before-switch",
		SessionID: protocol.SessionID(session),
		Text:      "finish after switch",
	})
	delivering.Await()
	selectProfile(app, side.ID)
	delivering.Release()
	<-handed
	turnEnded(observer, session, sending)

	requireTalked(t, "follow-up send", talkToChat(observer, "after-switch", protocol.ChatSendMessage{
		Cmd:       protocol.CmdChatSend,
		RequestID: "after-switch",
		SessionID: protocol.SessionID(session),
		Text:      "are you there",
	}))
	screen.awaitRow(func(r chatRow) bool { return r.Text == "you said: are you there" })
	if !slices.ContainsFunc(screen.rows, func(r chatRow) bool { return r.Text == "you said: finish after switch" }) {
		t.Fatalf("the chat's rows after switching profile mid-send are %+v; want the in-flight send answered", screen.rows)
	}

	_ = testworld.Request(app, protocol.GetSettingsMessage{
		Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr("sync-after-chat-send"),
	}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return protocol.Deref(m.RequestID) == "sync-after-chat-send"
	})
	for _, raw := range app.Log() {
		var result protocol.ChatResultMessage
		if json.Unmarshal(raw, &result) == nil && result.Event == protocol.EventChatResult && result.RequestID == "send-before-switch" {
			t.Errorf("the client got chat_result for a chat in the profile it left: %s", raw)
		}
	}
}
