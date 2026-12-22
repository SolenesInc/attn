package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func attnxChat(t *testing.T) (*world, *testworld.Peer, string) {
	t.Helper()
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	return w, app, attnxChatFake().idle(t, w, app)
}

func TestAnAttnxThatDiesInTheMiddleOfAnAnswerGoesOnWithItsRunAndTheChatShowsOneAnswer(t *testing.T) {
	_, app, session := attnxChat(t)
	shown := rowTexts(turnRows(t, app, session, sendToChat(t, app, session, "words-1", "die")))
	if want := []string{"user: die", "notice: Asking the model again: The process ended while the model answered.", "assistant: went on"}; !slices.Equal(shown, want) {
		t.Fatalf("the chat shows %q, want %q", shown, want)
	}
}

func TestWordsThatAnAttnxDiedBeforeTakingReachTheNextOneOnce(t *testing.T) {
	_, app, session := attnxChat(t)
	shown := rowTexts(turnRows(t, app, session, sendToChat(t, app, session, "words-1", "drop")))
	if want := []string{"user: drop", "assistant: you said: drop"}; !slices.Equal(shown, want) {
		t.Fatalf("the chat shows %q, want %q", shown, want)
	}
}

func TestAnAnswerThatAnAttnxShowsAgainIsInTheChatOnceAndTheNextWordsAreAnswered(t *testing.T) {
	_, app, session := attnxChat(t)
	answerTo(t, app, session, "words-1", "unplaced")
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatalf("after an answer without a position the chat answered %q", got)
	}
	shown := rowTexts(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows)
	if want := []string{"user: unplaced", "assistant: said once", "user: and now?", "assistant: you said: and now?"}; !slices.Equal(shown, want) {
		t.Fatalf("the chat shows %q, want %q", shown, want)
	}
}

func TestAnAttnxChatWhoseKeyIsGoneEndsItsRunSayingSoAndGoesOnOnceItHasOneAgain(t *testing.T) {
	_, app, session := attnxChat(t)
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "")
	mark := sendToChat(t, app, session, "words-1", "die")
	screen := watchChat(t, app, session, "screen-1", nil)
	cut := screen.awaitRow(func(r chatRow) bool { return r.Outcome == "cut_short" })
	if !strings.Contains(cut.Message, setting.AttnxOpenAIKey.Key) {
		t.Fatalf("the run ended with %q, want it to name the setting that is missing", cut.Message)
	}
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	sendToChat(t, app, session, "words-2", "and now?")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "went on" })
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: and now?" })
}

func TestASteerThatAnInterruptOvertakesReachesAttnxAfterIt(t *testing.T) {
	w, app, session := attnxChat(t)
	cli := w.Client()
	registerSessions(t, w, cli, "lead")
	held, _ := attnxChatFake().held(t)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", held)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	sendToChat(t, app, session, "words-2", "only the payment step")
	w.AwaitACPRead(fakeagent.AttnxSteer)
	if sent := sendPeerMessage(t, cli, "lead", session, "Leave the build alone.", "interrupt"); sent.Status != protocol.AgentMsgStatusInterrupted {
		t.Fatalf("the interrupt = %+v, want interrupted", sent)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: only the payment step" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
}

func TestASteerThatWaitsAsAnAttnxRunFailsIsAnsweredInARunOfItsOwn(t *testing.T) {
	w, app, session := attnxChat(t)
	held, release := attnxChatFake().held(t)
	fails := strings.Replace(held, "gate", "fail", 1)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", fails)
	w.AwaitACPRead(fakeagent.AttnxPrompt)
	sendToChat(t, app, session, "words-2", "and the tests")
	w.AwaitACPRead(fakeagent.AttnxSteer)
	release()
	if end := screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" }); end.Outcome != "failed" {
		t.Fatalf("the run whose model failed ends as %q, want failed", end.Outcome)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: and the tests" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
}

func TestAnAttnxChatWhoseKeyWasRefusedRunsWithTheOneSetSince(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	setSetting(t, app, setting.AttnxChatEnabled.Key, "true")
	setSetting(t, app, setting.AttnxOpenAIKey.Key, fakeagent.FakeAttnxRefusedKey)
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "hello")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.Outcome == "failed" })
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-corrected")
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatalf("with the corrected key the chat answered %q", got)
	}
}

func TestAnAttnxChatWhoseSessionIsGoneSaysSoAndTheNextWordsStartANewOne(t *testing.T) {
	w, app, session := attnxChat(t)
	turnRows(t, app, session, sendToChat(t, app, session, "words-1", "hello"))
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-2", "lose")
	screen.awaitRow(func(r chatRow) bool { return r.Event == "reset" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got := answerTo(t, app, session, "words-3", "and now?"); !strings.HasSuffix(got, "and now?") {
		t.Fatalf("after its session was gone the chat answered %q, want an answer to the words", got)
	}
	held, refuse := attnxChatFake().held(t)
	lost := w.PauseAt(pausepoint.AttnxSessionLost)
	sendToChat(t, app, session, "words-4", strings.Replace(held, "gate", "lose", 1))
	lost.Await()
	sendToChat(t, app, session, "words-5", "still there?")
	refuse()
	w.AwaitACPRead(fakeagent.AttnxRefused)
	lost.Release()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && strings.HasSuffix(r.Text, "still there?") })
}

func TestAnAttnxChatRunsOnThePickedModelAndCallsAttnsTools(t *testing.T) {
	w, app, session := attnxChat(t)
	if got := answerTo(t, app, session, "words-1", "model"); got != "on openai/gpt-6.1-terra at default" {
		t.Fatalf("a chat with no model picked ran %q, want attnx's first model", got)
	}
	requireTalked(t, "pick a model", pickModel(t, app, session, "model-1", "openai/gpt-6-luna", "high"))
	if got := answerTo(t, app, session, "words-2", "model"); got != "on openai/gpt-6-luna at high" {
		t.Fatalf("after the pick the chat ran %q, want the picked model and effort", got)
	}
	opened := w.AwaitACPRead(fakeagent.AttnxOpen)
	if !strings.Contains(opened.Instructions, "attn") {
		t.Fatalf("attnx was opened with the instructions %q, want attn's", opened.Instructions)
	}
	if got := answerTo(t, app, session, "words-3", "record return presence()"); !strings.Contains(got, session) {
		t.Fatalf("attn's tool answered %q, want the chat's own session", got)
	}
}

func TestAPermissionModeChosenAsAttnxNotesItsModelHoldsTheFirstCommand(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	noted := w.PauseAt(pausepoint.AttnxModelNoted)
	session := acpChat(t, w, app, fakeagent.Attnx, "")
	noted.Await()
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	noted.Release()
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "ask rm -rf build")
	call := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && (r.Approval != nil || r.Status != "running") })
	if call.Approval == nil || call.Approval.State != "waiting" {
		t.Fatalf("on Accept edits the command shows as %+v, want it waiting for the user", call)
	}
}

func TestAProgramOfAnAttnxChatRunsAndItsCommandWaitsForTheUser(t *testing.T) {
	_, app, session := attnxChat(t)
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "program make build")
	asked := screen.awaitRow(func(r chatRow) bool { return r.Approval != nil })
	if asked.Subject != "make build" {
		t.Fatalf("the user is asked about %q, want the command that the program runs", asked.Subject)
	}
}

func TestAnAttnxChatIsOfferedOnlyWithItsSettingOn(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	offered := func(h protocol.Harness) bool { return h.Chat != nil && h.Chat.Offered }
	catalog := testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
		codex, ok := testworld.FindHarness(m.Harnesses, "codex")
		return ok && offered(codex)
	})
	if attnx, _ := testworld.FindHarness(catalog.Harnesses, "attnx"); offered(attnx) {
		t.Fatalf("with its setting off attnx shows as %+v, want it not offered", *attnx.Chat)
	}
	setSetting(t, app, setting.AttnxChatEnabled.Key, "true")
	testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
		attnx, ok := testworld.FindHarness(m.Harnesses, "attnx")
		return ok && offered(attnx)
	})
}
