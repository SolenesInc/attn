package daemon_test

import (
	"math"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

const claudeInAttnx = "anthropic/claude-opus-5-6"

func attnxChat(t *testing.T) (*world, *testworld.Peer, string) {
	t.Helper()
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	return w, app, attnxChatFake().idle(t, w, app)
}

func TestReloadingAnIdleChatStartsANewProcessOnTheSavedConversation(t *testing.T) {
	w, app, session := attnxChat(t)
	turnRows(t, app, session, sendToChat(t, app, session, "words-1", "check the build"))
	first := w.AwaitACPRead(fakeagent.AttnxOpen)
	reloadChat(t, app, session)
	next := w.AwaitACPRead(fakeagent.AttnxOpen)
	if next.PID == first.PID || next.Session != first.Session || first.Session == "" {
		t.Fatalf("reload took process %d on %q to %d on %q, want a new process on the same conversation", first.PID, first.Session, next.PID, next.Session)
	}
	if got := answerTo(t, app, session, "words-2", "and the tests?"); got != "you said: and the tests?" {
		t.Fatalf("after reload the chat answered %q", got)
	}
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

func TestTwoProblemsWithOneMCPServerBothShowInAnAttnxChatThatGoesOnAnswering(t *testing.T) {
	_, app, session := attnxChat(t)
	turnRows(t, app, session, sendToChat(t, app, session, "words-1", "problems"))
	turnRows(t, app, session, sendToChat(t, app, session, "words-2", "problems"))
	shown := rowTexts(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows)
	want := []string{
		"user: problems",
		"notice: attnx has a problem with the MCP server docs: its tool read.file has a name that cannot be used",
		"notice: attnx has a problem with the MCP server docs: its tool read_file has a name that cannot be used",
		"assistant: answered with neither tool",
		"user: problems",
		"assistant: answered with neither tool",
	}
	if !slices.Equal(shown, want) {
		t.Fatalf("the chat shows %q, want each problem once: %q", shown, want)
	}
}

func TestAnAttnxWhoseWordsTheChatCannotKeepIsReplacedAndTheChatSaysSo(t *testing.T) {
	w, app, session := attnxChat(t)
	w.stack.FireTimers(harness.ChatRetryTimer)
	rows := turnRows(t, app, session, sendToChat(t, app, session, "words-1", "repeat"))
	if end := rows[len(rows)-1]; end.Outcome != "failed" || end.failed().Kind != protocol.ChatFailureKindAttnFailed || protocol.Deref(end.failed().Details) == "" {
		t.Fatalf("the chat ends with %+v, want a run that failed because the chat could not go on", end)
	}
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatalf("after words that the chat could not keep it answered %q", got)
	}
	rows = readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if shown := rowTexts(rows); slices.Contains(shown, "assistant: went on") {
		t.Fatalf("the chat shows %q, want the failed run left as it ended", shown)
	}
}

func requireAttnxRefusal(t *testing.T, app *testworld.Peer, session, request, why string) {
	t.Helper()
	reply := talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "do not send"})
	if reply.Success || !strings.Contains(testworld.Refusal(reply), why) {
		t.Fatalf("sending to a model which cannot answer: %+v (%q), want a refusal naming %q", reply, testworld.Refusal(reply), why)
	}
}

func TestAnAttnxChatWhoseKeyIsGoneRefusesBeforeTakingTheWordsAndGoesOnOnceItHasOneAgain(t *testing.T) {
	w, app, session := attnxChat(t)
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "")
	requireAttnxRefusal(t, app, session, "words-1", setting.AttnxOpenAIKey.Key)
	if rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows; len(rows) != 0 || w.ACPReadCount(fakeagent.AttnxPrompt) != 0 {
		t.Fatalf("a refused message reached the chat: %v", rowTexts(rows))
	}
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatal(got)
	}
}

func TestAttnxReturnsQueuedWordsWhenTheKeyGoesAwayAndContinuesThemOnlyOnceItIsBack(t *testing.T) {
	w, app, session := attnxChat(t)
	key := setting.AttnxOpenAIKey.Key
	held, release := attnxChatFake().held(t)
	screen := watchChat(t, app, session, "queue", nil)
	sendToChat(t, app, session, "in-progress", held)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	const words = "keep these words"
	sent := protocol.SessionID(session)
	requireTalked(t, "queue", talkToChat(app, "queued", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "queued", SessionID: sent, Text: words, AfterTurn: protocol.Ptr(true)}))
	setSetting(t, app, key, "")
	release()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "user" && r.Text == words })
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "end" && r.NotStarted && strings.Contains(protocol.Deref(r.failed().Details), key)
	})
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	resume := func(id string) protocol.ChatResultMessage {
		return talkToChat(app, id, protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: id, SessionID: sent})
	}
	if result := resume("too-soon"); result.Success || !strings.Contains(testworld.Refusal(result), key) {
		t.Fatalf("continue without a key: %+v", result)
	}
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: sent}).Rows
	if slices.ContainsFunc(rows, func(r chatRow) bool { return r.Event == "continued" }) || w.ACPReadCount(fakeagent.AttnxPrompt) != 1 {
		t.Fatalf("a refused continue changed the run: %v", rowTexts(rows))
	}
	setSetting(t, app, key, "sk-back")
	requireTalked(t, "continue after fixing the key", resume("retry"))
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: "+words })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got := w.ACPReadCount(fakeagent.AttnxPrompt); got != 2 {
		t.Fatalf("%d prompts, want one for each message", got)
	}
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
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-new-for-next-run")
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
	w.awaitJobsSettled()
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "hello")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.Outcome == "failed" })
	requireAttnxRefusal(t, app, session, "refused", "OpenAI refused the key")
	if fresh := harnessCatalog(app, "attnx", protocol.SessionKindChat, true); !fresh.Success || attnxConnection(t, app, "openai").State != "connected" {
		t.Fatalf("OpenAI listed models again but the key stayed refused: %+v", fresh)
	}
	turnEnded(app, session, sendToChat(t, app, session, "still-refused", "again"))
	requireAttnxRefusal(t, app, session, "refused-again", "OpenAI refused the key")
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-corrected")
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatalf("with the corrected key the chat answered %q", got)
	}
}

func TestAnAttnxReattachedAfterADaemonRestartCannotRefuseTheNewKey(t *testing.T) {
	w, app := attnxWithNoKey(t)
	key := setting.AttnxOpenAIKey.Key
	setSetting(t, app, key, fakeagent.FakeAttnxRefusedKey)
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	path, refuse := gate(t, "refuse")
	sendToChat(t, app, session, "first", "fail "+path)
	w.AwaitACPRead(fakeagent.AttnxPrompt)
	if !slices.Contains(w.AwaitACPRead(fakeagent.AttnxOpen).Env, "OPENAI_API_KEY="+fakeagent.FakeAttnxRefusedKey) {
		t.Fatal("the first run did not use the old key")
	}
	setSetting(t, app, key, "sk-replacement")
	w.restart()
	app = w.App()
	screen := watchChat(t, app, session, "recovered", nil)
	screen.awaitState(statusIs(protocol.ChatStatusWorking))
	w.awaitJobsSettled()
	refuse()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.failed().Kind == protocol.ChatFailureKindKeyRefused })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got := answerTo(t, app, session, "second", "again"); got != "you said: again" {
		t.Fatalf("the old process refused the key and the chat answered %q", got)
	}
	if !slices.Contains(w.AwaitACPRead(fakeagent.AttnxOpen).Env, "OPENAI_API_KEY=sk-replacement") {
		t.Fatal("the next run did not use the replacement key")
	}
}

func TestAnAttnxChatWithAnAnthropicKeyAloneRunsClaudeAndTakesNoKeyOrAddressFromTheShell(t *testing.T) {
	t.Setenv("OPENAI_API_KEY", "sk-of-the-shell")
	t.Setenv("OPENCODE_API_KEY", "oc_sk_shell")
	t.Setenv("OPENAI_BASE_URL", "http://gateway.test/v1")
	t.Setenv("ANTHROPIC_BASE_URL", "http://gateway.test")
	t.Setenv("ATTNX_OPENCODE_URL", "http://gateway.test")
	t.Setenv("ATTNX_CHATGPT_URL", "http://gateway.test")
	t.Setenv("ATTNX_MODELS_URL", "http://gateway.test")
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	turnChatsOn(t, app, fakeagent.Attnx)
	checkModels := func(want string) {
		t.Helper()
		catalog := harnessCatalog(app, string(fakeagent.Attnx), protocol.SessionKindChat, false)
		found := false
		for _, m := range catalog.Models {
			if protocol.Deref(m.Default) {
				t.Fatalf("Attnx chose %s by itself", m.ID)
			}
			if m.ID == want {
				found = true
				if m.Access != "supported" {
					t.Fatalf("%s is not offered: %+v", want, m)
				}
			}
			if m.Access == "unsupported" && (protocol.Deref(catalog.TierDefaults.Light) == m.ID || protocol.Deref(catalog.TierDefaults.Standard) == m.ID || protocol.Deref(catalog.TierDefaults.Deep) == m.ID) {
				t.Fatalf("unavailable model %s in tier defaults", m.ID)
			}
		}
		if !found {
			t.Fatalf("no %s in %+v", want, catalog)
		}
	}
	checkModels(terraInAttnx)
	setSetting(t, app, setting.AttnxAnthropicKey.Key, "sk-ant-attnx")
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "")
	checkModels(claudeInAttnx)
	w.awaitJobsSettled()
	w.DropACPReads(fakeagent.AttnxRefresh)
	if refreshed := harnessCatalog(app, string(fakeagent.Attnx), protocol.SessionKindChat, true); !refreshed.Success {
		t.Fatal(protocol.Deref(refreshed.Error))
	}
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr(claudeInAttnx) })
	if got := answerTo(t, app, session, "words-1", "model"); got != "on "+claudeInAttnx+" at default" {
		t.Fatalf("with a key of Anthropic alone the chat answered %q", got)
	}
	for _, command := range []string{fakeagent.AttnxRefresh, fakeagent.AttnxOpen} {
		env := w.AwaitACPRead(command).Env
		if !slices.Contains(env, "ANTHROPIC_API_KEY=sk-ant-attnx") {
			t.Fatalf("%s runs without the key that is set", command)
		}
		for _, name := range []string{"OPENAI_API_KEY", "OPENAI_BASE_URL", "ANTHROPIC_BASE_URL", "OPENCODE_API_KEY", "ATTNX_OPENCODE_URL", "ATTNX_CHATGPT_URL", "ATTNX_MODELS_URL"} {
			if slices.ContainsFunc(env, func(v string) bool { return strings.HasPrefix(v, name+"=") }) {
				t.Errorf("%s runs with the %s of the shell", command, name)
			}
		}
	}
	state := watchChat(t, app, session, "screen-1", nil).awaitState(func(s protocol.ChatState) bool { return s.ContextWindow != nil })
	if *state.ContextWindow != 1_000_000 || protocol.Deref(state.CompactThreshold) != 872_000 {
		t.Fatalf("the chat shows a window of %d compacting at %d", *state.ContextWindow, protocol.Deref(state.CompactThreshold))
	}
}

func TestAnAttnxChatThatMovesToClaudeSaysWhichKeyItNeedsAndGoesOnOnceItIsSet(t *testing.T) {
	w, app, session := attnxChat(t)
	turnEnded(app, session, sendToChat(t, app, session, "words-1", "hello"))
	first := w.AwaitACPRead(fakeagent.AttnxOpen).Session
	requireTalked(t, "pick Claude", pickModel(t, app, session, "model-1", claudeInAttnx, "high"))
	requireAttnxRefusal(t, app, session, "words-2", setting.AttnxAnthropicKey.Key)

	setSetting(t, app, setting.AttnxAnthropicKey.Key, "sk-ant-attnx")
	onClaude := rowTexts(turnRows(t, app, session, sendToChat(t, app, session, "words-3", "model")))
	if got := onClaude[len(onClaude)-1]; got != "assistant: on "+claudeInAttnx+" at high" {
		t.Fatalf("once the key is set the chat ends with %q", got)
	}
	if again := w.AwaitACPRead(fakeagent.AttnxOpen).Session; again != first {
		t.Fatalf("Claude went on with the session %q, want the chat's own %q", again, first)
	}
	requireTalked(t, "pick GPT", pickModel(t, app, session, "model-2", "openai/gpt-6-luna", "low"))
	if got := answerTo(t, app, session, "words-4", "model"); got != "on openai/gpt-6-luna at low" {
		t.Fatalf("back on GPT the chat answered %q", got)
	}
	w.AwaitACPRead(fakeagent.AttnxConfigure)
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
		t.Fatalf("a chat started on Terra ran %q, want the picked model", got)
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

// leavesACommand has the chat's attnx start a command in the background, and returns the command and its end.
func leavesACommand(t *testing.T, app *testworld.Peer, session, request string) (command string, ends func()) {
	t.Helper()
	path, ends := gate(t, request)
	restsOnBackground(app, session, sendToChat(t, app, session, request, "leave "+path))
	return "wait " + path, ends
}

func TestAnOpenCodeKeyDoesNotHoldOrRestartAnOpenAIChatWithABackgroundCommand(t *testing.T) {
	w, app, session := attnxChat(t)
	command, ends := leavesACommand(t, app, session, "start")
	setSetting(t, app, setting.AttnxOpenCodeKey.Key, "subscribed")
	if got := answerTo(t, app, session, "during", "still there?"); got != "you said: still there?" {
		t.Fatal(got)
	}
	screen := watchChat(t, app, session, "while-running", nil)
	screen.awaitBackground(command)
	ends()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "the command ended: done" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got := answerTo(t, app, session, "after", "now?"); got != "you said: now?" || w.ACPReadCount(fakeagent.AttnxOpen) != 1 {
		t.Fatalf("after the command: %q, %d starts", got, w.ACPReadCount(fakeagent.AttnxOpen))
	}
}

func TestAnAttnxChatKeepsItsAttnxThroughAFailedRunAndASettingChangeWhileACommandRunsInTheBackground(t *testing.T) {
	w, app, session := attnxChat(t)
	command, ends := leavesACommand(t, app, session, "words-1")
	w.advance(24 * time.Hour)
	screen := watchChat(t, app, session, "screen-1", nil)
	fails, release := gate(t, "fails")
	mark := sendToChat(t, app, session, "words-2", "fail "+fails)
	release()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.Outcome == "failed" })
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	setSetting(t, app, "bots_enabled", "true")
	if got := answerTo(t, app, session, "words-3", "how is it going?"); got != "you said: how is it going?" {
		t.Fatalf("with a command in the background the chat answered %q", got)
	}
	if opened := w.ACPReadCount(fakeagent.AttnxOpen); opened != 1 {
		t.Fatalf("attn started attnx %d times while its command ran, want once", opened)
	}
	ends()
	screen.awaitRow(func(r chatRow) bool { return r.Event == "background" && r.Text == command+" finished" })
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "the command ended: done" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	answerTo(t, app, session, "words-4", "and now?")
	if opened := w.ACPReadCount(fakeagent.AttnxOpen); opened != 2 {
		t.Fatalf("once its command had ended attn had started attnx %d times, want again with the new commands", opened)
	}
}

func TestAnAttnxChatThatAsksForItsCommandsStopsOneInTheBackgroundUnasked(t *testing.T) {
	_, app, session := attnxChat(t)
	leavesACommand(t, app, session, "words-1")
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	screen := watchChat(t, app, session, "screen-1", nil)
	if got := answerTo(t, app, session, "words-2", "halt"); got != "nothing runs any more" {
		t.Fatalf("a chat that stops its command answered %q", got)
	}
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	screen.awaitBackground()
}

func TestAStopLeavesTheEndOfACommandInTheBackgroundForTheNextWords(t *testing.T) {
	w, app, session := attnxChat(t)
	command, ends := leavesACommand(t, app, session, "words-1")
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitBackground(command)
	held, _ := attnxChatFake().held(t)
	sendToChat(t, app, session, "words-2", held)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "before the gate" })
	ends()
	screen.awaitBackground()
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session)}))
	w.AwaitACPRead(fakeagent.AttnxStop)
	screen.awaitRow(func(r chatRow) bool { return r.Event == "background" && r.Text == command+" finished" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got := answerTo(t, app, session, "words-3", "and now?"); got != "you said: and now?" {
		t.Fatalf("after the stop the chat answered %q", got)
	}
}

func TestReloadingAnAttnxChatStopsItsBackgroundCommand(t *testing.T) {
	_, app, session := attnxChat(t)
	command, _ := leavesACommand(t, app, session, "words-1")
	screen := watchChat(t, app, session, "screen-1", nil)
	reloadChat(t, app, session)
	screen.awaitRow(func(r chatRow) bool { return r.Event == "background" && r.Text == command+" was interrupted" })
	screen.awaitBackground()
}

func TestReloadingAnAttnxChatEndsTheRunBeforeSwitchingHarness(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx, fakeagent.Codex)
	app := w.App()
	session := attnxChatFake().idle(t, w, app)
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "ask make build")
	call := screen.awaitRow(func(r chatRow) bool { return r.Approval != nil && r.Approval.State == "waiting" })
	requireTalked(t, "pick Codex while attnx waits", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
	reloadChat(t, app, session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.Agent == string(fakeagent.Codex) && s.State == protocol.SessionStateIdle
	})
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if !slices.ContainsFunc(rows, func(r chatRow) bool { return r.Outcome == "cut_short" }) {
		t.Fatalf("after switching to Codex the chat shows %q, want the attnx run cut short", rowTexts(rows))
	}
	if !slices.ContainsFunc(rows, func(r chatRow) bool { return r.ID == call.ID && r.Approval != nil && r.Approval.State == "cancelled" }) {
		t.Fatalf("the approval for %q was not cancelled", call.Subject)
	}
	if got := answerTo(t, app, session, "words-2", "model"); !strings.Contains(got, "gpt-6.2-astra") {
		t.Fatalf("after the switch the chat answered %q, want Codex's Astra", got)
	}
	switchTo(t, app, session, "model-2", fakeagent.Attnx, "openai/gpt-6-luna")
	back := watchChat(t, app, session, "screen-2", nil)
	sendToChat(t, app, session, "words-3", "and now?")
	row := back.awaitRow(func(r chatRow) bool {
		return r.Approval != nil && r.Approval.State == "waiting" || r.Tag == "assistant" && strings.HasSuffix(r.Text, "and now?")
	})
	if row.Approval != nil {
		t.Fatalf("switching back asked again about %q", row.Subject)
	}
}

func TestAnAttnxChatThatSwitchesHarnessSaysThatItsCommandWasInterrupted(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx, fakeagent.Codex)
	app := w.App()
	session := attnxChatFake().idle(t, w, app)
	command, _ := leavesACommand(t, app, session, "words-1")
	screen := watchChat(t, app, session, "screen-1", nil)
	switchTo(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra")
	screen.awaitRow(func(r chatRow) bool { return r.Event == "background" && r.Text == command+" was interrupted" })
	screen.awaitBackground()
	switchTo(t, app, session, "model-2", fakeagent.Attnx, "openai/gpt-6-luna")
	sendToChat(t, app, session, "words-2", "and now?")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && strings.HasSuffix(r.Text, "and now?") })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	said := slices.DeleteFunc(rows, func(r chatRow) bool { return r.Event != "background" })
	if len(said) != 1 {
		t.Fatalf("the chat says %q, want once that the command was interrupted", rowTexts(said))
	}
}

func TestARunThatAnAttnxStartsItselfCanBeStoppedAndOutlivesADaemonRestartBeforeItsFirstWords(t *testing.T) {
	startsItself := func(t *testing.T) (w *world, app *testworld.Peer, session string, screen *chatScreen, fails func()) {
		w, app, session = attnxChat(t)
		path, ends := gate(t, "ends")
		holds, fails := gate(t, "holds")
		restsOnBackground(app, session, sendToChat(t, app, session, "words-1", "leave "+path+" fail "+holds))
		screen = watchChat(t, app, session, "screen-1", nil)
		ends()
		screen.awaitState(statusIs(protocol.ChatStatusWorking))
		return w, app, session, screen, fails
	}
	t.Run("stopped", func(t *testing.T) {
		w, app, session, screen, _ := startsItself(t)
		requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session)}))
		w.AwaitACPRead(fakeagent.AttnxStop)
		screen.awaitRow(func(r chatRow) bool { return r.Event == "interrupted" })
		screen.awaitState(statusIs(protocol.ChatStatusIdle))
	})
	t.Run("under a restarted daemon", func(t *testing.T) {
		w, _, session, _, fails := startsItself(t)
		w.restart()
		app := w.App()
		screen := watchChat(t, app, session, "screen-2", nil)
		screen.awaitState(statusIs(protocol.ChatStatusWorking))
		fails()
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.Outcome == "failed" })
		screen.awaitState(statusIs(protocol.ChatStatusIdle))
		testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	})
}

func TestWordsThatCrossTheStartOfARunOfAttnxsOwnGetTheirOwnEnd(t *testing.T) {
	t.Run("a message whose run fails", func(t *testing.T) {
		_, app, session := attnxChat(t)
		restsOnBackground(app, session, sendToChat(t, app, session, "words-1", "leave next"))
		screen := watchChat(t, app, session, "screen-1", nil)
		fails, release := gate(t, "fails")
		sendToChat(t, app, session, "words-2", "fail "+fails)
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "the command ended: done" })
		release()
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.Outcome == "failed" })
		screen.awaitState(statusIs(protocol.ChatStatusIdle))
	})
	t.Run("a message behind a run that fails", func(t *testing.T) {
		_, app, session := attnxChat(t)
		fails, release := gate(t, "fails")
		restsOnBackground(app, session, sendToChat(t, app, session, "words-1", "leave next fail "+fails))
		screen := watchChat(t, app, session, "screen-1", nil)
		sendToChat(t, app, session, "words-2", "hello")
		release()
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.Outcome == "failed" })
		screen.awaitState(statusIs(protocol.ChatStatusIdle))
		sendToChat(t, app, session, "words-3", "still there?")
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: still there?" })
		screen.awaitState(statusIs(protocol.ChatStatusIdle))
		shown := rowTexts(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows)
		want := []string{"user: hello", "notice: wait next finished", "end: ", "user: still there?", "assistant: you said: hello", "assistant: you said: still there?"}
		if got := shown[max(0, len(shown)-len(want)):]; !slices.Equal(got, want) {
			t.Fatalf("the chat ends with %q, want %q", got, want)
		}
	})
	t.Run("a compaction", func(t *testing.T) {
		_, app, session := attnxChat(t)
		restsOnBackground(app, session, sendToChat(t, app, session, "words-1", "leave next"))
		turnEnded(app, session, sendToChat(t, app, session, "compact-1", "/compact"))
		rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
		if got, want := compactionLines(rows), []string{"Compacted on request · 272k → 20k tokens"}; !slices.Equal(got, want) {
			t.Fatalf("a compaction asked for as attnx started a run shows as %q in %q, want %q", got, rowTexts(rows), want)
		}
	})
}

func TestAPermissionModeChosenBeforeTheAttnxModelHoldsTheFirstCommand(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	turnChatsOn(t, app, fakeagent.Attnx)
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = nil })
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	requireTalked(t, "choose Terra", pickModel(t, app, session, "pick", terraInAttnx, ""))
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "ask rm -rf build")
	call := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && (r.Approval != nil || r.Status != "running") })
	if call.Approval == nil || call.Approval.State != "waiting" {
		t.Fatalf("on Accept edits the command shows as %+v, want it waiting for the user", call)
	}
}

func TestAChatThatWaitsForAKeyStillAsksForItsCommandsOnceToldTo(t *testing.T) {
	w, app, session := attnxChat(t)
	screen := watchChat(t, app, session, "screen-1", nil)
	held, release := attnxChatFake().held(t)
	sendToChat(t, app, session, "words-1", held)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "before the gate" })
	requireTalked(t, "pick Claude", pickModel(t, app, session, "model-1", claudeInAttnx, "high"))
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	w.AwaitACPRead(fakeagent.AttnxConfigure)
	requireAttnxRefusal(t, app, session, "no-key", setting.AttnxAnthropicKey.Key)
	setSetting(t, app, setting.AttnxAnthropicKey.Key, "sk-ant-attnx")
	sendToChat(t, app, session, "words-2", "ask rm -rf build")
	release()
	call := screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "call" && r.Subject == "rm -rf build" && (r.Approval != nil || r.Status != "running")
	})
	if call.Approval == nil || call.Approval.State != "waiting" {
		t.Fatalf("on Accept edits the command shows as %+v, want it waiting for the user", call)
	}
}

func TestAProgramOfAnAttnxChatHoldsItsCallsAndTheirQuestions(t *testing.T) {
	_, app, session := attnxChat(t)
	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	screen := watchChat(t, app, session, "screen-1", nil)
	mark := sendToChat(t, app, session, "words-1", "program make build")
	program := screen.awaitRow(func(r chatRow) bool { return r.Waiting == 1 })
	if want := `await tools.bash({command: "make build"})`; program.Subject != want {
		t.Fatalf("the program shows as %q, want its code %q", program.Subject, want)
	}
	id := protocol.SessionID(session)
	waiting := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, Waiting: protocol.Ptr(true)}).Rows
	if len(waiting) != 1 || waiting[0].Subject != "make build" {
		t.Fatalf("the user is asked about %+v, want the command that the program runs", waiting)
	}
	requireTalked(t, "yes-1", approve(t, app, session, waiting[0].ID, "yes-1", "now", ""))
	rows := turnRows(t, app, session, mark)
	want := []string{"notice: " + person() + " switched from YOLO to Accept edits", "user: program make build", "call: ", "assistant: the program was done"}
	if got := rowTexts(rows); !slices.Equal(got, want) {
		t.Fatalf("the chat shows %q, want the program's command under the program: %q", got, want)
	}
	held := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: id, From: protocol.Ptr(int(program.Entry)), To: protocol.Ptr(int(rows[2].To)), Work: protocol.Ptr(program.ID)}).Rows
	if len(held) != 1 || held[0].Subject != "make build" || held[0].Status != "done" {
		t.Fatalf("the program unfolds to %+v, want the command it ran", held)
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

func TestEachModelCallOfAnAttnxRunIsRecordedOnceWithNoTextWhileAnalyticsIsOn(t *testing.T) {
	_, app, session := attnxChat(t)
	turnEnded(app, session, sendToChat(t, app, session, "words-1", "hello"))
	setAnalyticsEnabled(app, "true")
	turnEnded(app, session, sendToChat(t, app, session, "words-2", "and now?"))
	fails, release := gate(t, "fails")
	mark := sendToChat(t, app, session, "words-3", "fail "+fails)
	release()
	turnEnded(app, session, mark)
	setAnalyticsEnabled(app, "false")
	turnEnded(app, session, sendToChat(t, app, session, "words-4", "and then?"))
	setAnalyticsEnabled(app, "true")

	var got []string
	for _, record := range streamOutbox(t, app, analytics.StreamRun) {
		if record.Name == "agent_model_call" {
			got = append(got, string(record.Props))
		}
	}
	slices.Reverse(got)
	want := []string{
		`{"attempt":1,"duration_ms":5,"first_token_ms":4,"harness":"attnx","model":"openai/gpt-6.1-terra","outcome":"answered","tokens":{"cache_read":3,"cache_write":2,"input":10,"output":5},"usd":0.00003765}`,
		`{"attempt":1,"duration_ms":5,"harness":"attnx","model":"openai/gpt-6.1-terra","outcome":"failed","tokens":{"cache_read":0,"cache_write":0,"input":0,"output":0}}`,
	}
	if !slices.Equal(got, want) {
		t.Fatalf("the outbox holds %q, want %q", got, want)
	}
}

func TestALongRunOfAnAttnxChatCostsWhatItsManyCallsCostAndNotTheLongContextPriceOfOneCall(t *testing.T) {
	_, app, session := attnxChat(t)
	sendToChat(t, app, session, "words-1", "long")
	usage := awaitUsageTokens(app, session, fakeagent.AttnxLongRunTokens)
	if math.Abs(protocol.Deref(usage.CostUsd)-fakeagent.AttnxLongRunCost) > 1e-9 || usage.HasUnpricedUsage {
		t.Fatalf("after a run of many calls the chat's usage costs %v and has unpriced usage: %v; want it to cost %v in all", protocol.Deref(usage.CostUsd), usage.HasUnpricedUsage, fakeagent.AttnxLongRunCost)
	}
}
