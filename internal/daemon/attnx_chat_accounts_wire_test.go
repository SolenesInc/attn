package daemon_test

import (
	"os/exec"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

// runInTerminal runs what a sign-in or sign-out asks of the person's terminal, and answers how the daemon says it ended.
func runInTerminal(t *testing.T, app *testworld.Peer, agent string, in *protocol.ChatSignIn) *protocol.ChatSignIn {
	t.Helper()
	if in == nil || in.Phase != protocol.ChatSignInPhaseWaiting {
		t.Fatalf("%s started %+v, want it to wait on a command in a terminal", agent, in)
	}
	if out, err := exec.Command(in.Command[0], in.Command[1:]...).CombinedOutput(); err != nil {
		t.Fatalf("the person's terminal ran %q: %v: %s", in.Command, err, out)
	}
	return testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: agent, Flow: in.Flow, Exited: protocol.Ptr(true)}).SignIn
}

func signInToAttnx(t *testing.T, app *testworld.Peer) {
	t.Helper()
	agent := string(fakeagent.Attnx)
	in := runInTerminal(t, app, agent, testworld.StartChatSignIn(app, "", agent).SignIn)
	if in.Phase != protocol.ChatSignInPhaseSucceeded || protocol.Deref(in.Message) != fakeagent.AttnxAccount {
		t.Fatalf("the sign-in ended as %+v, want it succeeded as %q", in, fakeagent.AttnxAccount)
	}
}

func attnxWithNoKey(t *testing.T) (*world, *testworld.Peer) {
	t.Helper()
	w := newWorld(t, fakeagent.Attnx)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	setSetting(t, app, setting.AttnxChatEnabled.Key, "true")
	return w, app
}

func TestAnAttnxChatRunsOnAChatGPTSignInAlone(t *testing.T) {
	w, app := attnxWithNoKey(t)
	agent := string(fakeagent.Attnx)
	if out := testworld.ChatProvider(app, "", agent); out.Status != protocol.ChatProviderStatusSignedOut || !slices.Equal(out.SignIn, []string{"terminal"}) {
		t.Fatalf("with no key and nobody signed in attnx lists as %+v, want signed_out, signing in in a terminal", out)
	}

	signInToAttnx(t, app)
	if in := testworld.ChatProvider(app, "", agent); in.Status != protocol.ChatProviderStatusReady || protocol.Deref(in.Account) != fakeagent.AttnxAccount || !protocol.Deref(in.CanSignOut) {
		t.Fatalf("after the sign-in attnx lists as %+v, want ready as %q", in, fakeagent.AttnxAccount)
	}
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	if got := answerTo(t, app, session, "words-1", "model"); got != "on openai/gpt-6.2-sol at default" {
		t.Fatalf("the chat answered %q, want it on the model of the account", got)
	}
	state := watchChat(t, app, session, "screen-1", nil).awaitState(func(s protocol.ChatState) bool { return s.ContextWindow != nil })
	if *state.ContextWindow != 272_000 || protocol.Deref(state.CompactThreshold) != 244_800 {
		t.Fatalf("the chat shows a window of %d compacting at %d", *state.ContextWindow, protocol.Deref(state.CompactThreshold))
	}

	if out := runInTerminal(t, app, agent, testworld.StartChatSignOut(app, "", agent).SignOut); out.Phase != protocol.ChatSignInPhaseSignedOut {
		t.Fatalf("the sign-out ended as %+v", out)
	}
	if out := testworld.ChatProvider(app, "", agent); out.Status != protocol.ChatProviderStatusSignedOut || out.CanSignOut != nil {
		t.Fatalf("after the sign-out attnx lists as %+v, want signed_out", out)
	}
}

func TestAnAttnxChatWhoseChatGPTSignInEndedSaysSoAndGoesOnAfterTheNextSignIn(t *testing.T) {
	w, app := attnxWithNoKey(t)
	signInToAttnx(t, app)
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	turnEnded(app, session, sendToChat(t, app, session, "words-1", "hello"))

	w.EndAttnxSignIn()
	rows := turnRows(t, app, session, sendToChat(t, app, session, "words-2", "still there?"))
	if end := rows[len(rows)-1]; end.Tag != "end" || end.Reason != "signed_out" {
		t.Fatalf("once OpenAI ended the sign-in the chat's rows are %+v, want its run ended signed out and not answered on the key", rows)
	}
	if ended := testworld.ChatProvider(app, "", string(fakeagent.Attnx)); ended.Status != protocol.ChatProviderStatusSignedOut || protocol.Deref(ended.Message) == "" || !protocol.Deref(ended.CanSignOut) {
		t.Fatalf("with an ended sign-in attnx lists as %+v, want signed_out and saying why, so the app offers the sign-in and the sign-out", ended)
	}

	signInToAttnx(t, app)
	if got := answerTo(t, app, session, "words-3", "and now?"); got != "you said: and now?" {
		t.Fatalf("after the next sign-in the chat answered %q", got)
	}
}

func TestAnEndedChatGPTSignInCanBeSignedOutWhileClaudeAnswersOnAKeySoThatOpenAIAnswersOnItsKeyAgain(t *testing.T) {
	w, app := attnxWithNoKey(t)
	signInToAttnx(t, app)
	w.EndAttnxSignIn()
	agent := string(fakeagent.Attnx)
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	setSetting(t, app, setting.AttnxAnthropicKey.Key, "sk-attnx")
	ended := testworld.ChatProvider(app, "", agent)
	if ended.Status != protocol.ChatProviderStatusReady || protocol.Deref(ended.Account) != "Anthropic API key" || protocol.Deref(ended.Message) == "" || !protocol.Deref(ended.CanSignOut) || !slices.Equal(ended.SignIn, []string{"terminal"}) {
		t.Fatalf("with an ended sign-in and a key of Anthropic attnx lists as %+v, want ready on that key, saying that the sign-in ended, with both a sign-in and a sign-out", ended)
	}

	if out := runInTerminal(t, app, agent, testworld.StartChatSignOut(app, "", agent).SignOut); out.Phase != protocol.ChatSignInPhaseSignedOut {
		t.Fatalf("the sign-out ended as %+v", out)
	}
	if on := testworld.ChatProvider(app, "", agent); protocol.Deref(on.Account) != "OpenAI API key, Anthropic API key" || on.Message != nil || on.CanSignOut != nil {
		t.Fatalf("after the sign-out attnx lists as %+v, want it on both keys", on)
	}
}

func TestAttnxOnAnAPIKeyIsReadyAndOffersItsChatGPTSignInToo(t *testing.T) {
	_, app := attnxWithNoKey(t)
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	if on := testworld.ChatProvider(app, "", string(fakeagent.Attnx)); on.Status != protocol.ChatProviderStatusReady || protocol.Deref(on.Account) != "OpenAI API key" || !slices.Equal(on.SignIn, []string{"terminal"}) || on.CanSignOut != nil {
		t.Fatalf("with a key of OpenAI attnx lists as %+v, want ready on the key with a sign-in to offer", on)
	}
}
