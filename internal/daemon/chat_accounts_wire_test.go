package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func signedOutClaudeChat(t *testing.T) *testworld.Peer {
	t.Helper()
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	w.SignOutOfACP(fakeagent.ScriptedACPAgentName)
	return app
}

func startSignIn(app *testworld.Peer) protocol.ChatSignIn {
	app.T.Helper()
	started := testworld.StartChatSignIn(app, "", string(fakeagent.ClaudeChat), "claude")
	if !started.Success || started.SignIn == nil || started.SignIn.Phase != protocol.ChatSignInPhaseWaiting {
		app.T.Fatalf("starting claude's sign-in answered %+v (%s), want it waiting", started.SignIn, protocol.Deref(started.Error))
	}
	return *started.SignIn
}

func answerSignIn(app *testworld.Peer, in protocol.ChatSignIn, answer protocol.ChatSignInAnswerMessage) protocol.ChatSignIn {
	app.T.Helper()
	answer.Agent, answer.Provider, answer.Flow = string(fakeagent.ClaudeChat), in.Provider, in.Flow
	ended := testworld.AnswerChatSignIn(app, answer)
	if !ended.Success || ended.SignIn == nil {
		app.T.Fatalf("answering %s's sign-in: %s", in.Provider, protocol.Deref(ended.Error))
	}
	return *ended.SignIn
}

func TestEachChatProviderComesWithItsOfficialMarkThatTheAppAsksForByHash(t *testing.T) {
	w := newWorld(t, fakeagent.ClaudeChat, fakeagent.CodexChat, fakeagent.Agy)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	marks := []struct {
		agent    fakeagent.Harness
		provider string
		view     float64
		drawn    string
	}{
		{fakeagent.ClaudeChat, "claude", 257, `fill="#D97757"`},
		{fakeagent.CodexChat, "openai", 411, `fill="currentColor"`},
		{fakeagent.Agy, "agy", 24, `<mask`},
	}
	providers := map[fakeagent.Harness]protocol.HarnessProvider{}
	testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
		for _, mark := range marks {
			if h, ok := testworld.FindHarness(m.Harnesses, string(mark.agent)); ok && h.Provider != nil {
				providers[mark.agent] = *h.Provider
			}
		}
		return len(providers) == len(marks)
	})
	for _, mark := range marks {
		provider := providers[mark.agent]
		hash := protocol.Deref(provider.Logo)
		if provider.ID != mark.provider || hash == "" {
			t.Fatalf("%s in the harness catalog names provider %+v, want %s with a logo hash", mark.agent, provider, mark.provider)
		}
		logo := requestLogo(app, hash)
		if !logo.Success || logo.Logo == nil || logo.Logo.View != mark.view || !strings.Contains(logo.Logo.Body, mark.drawn) {
			t.Fatalf("harness_logo for %s's hash = %+v, want its %v-unit official mark with %s", mark.provider, logo, mark.view, mark.drawn)
		}
	}
}

func TestACancelledOrFailedSignInLeavesTheProviderSignedOut(t *testing.T) {
	app := signedOutClaudeChat(t)
	cancelled := startSignIn(app)
	if ended := answerSignIn(app, cancelled, protocol.ChatSignInAnswerMessage{Cancel: protocol.Ptr(true)}); ended.Phase != protocol.ChatSignInPhaseCancelled {
		t.Fatalf("a cancelled sign-in ended %+v, want cancelled", ended)
	}
	failed := startSignIn(app)
	if failed.Flow == cancelled.Flow {
		t.Fatal("a sign-in after a cancelled one answered the cancelled flow")
	}
	if ended := answerSignIn(app, failed, protocol.ChatSignInAnswerMessage{Exited: protocol.Ptr(false)}); ended.Phase != protocol.ChatSignInPhaseFailed {
		t.Fatalf("a sign-in whose terminal failed ended %+v, want failed", ended)
	}
	if ended := answerSignIn(app, startSignIn(app), protocol.ChatSignInAnswerMessage{Exited: protocol.Ptr(true)}); ended.Phase != protocol.ChatSignInPhaseFailed || protocol.Deref(ended.Message) == "" {
		t.Fatalf("a sign-in whose terminal exited without signing in ended %+v, want failed with why", ended)
	}
	if claude := testworld.ChatProviders(app, "", string(fakeagent.ClaudeChat))["claude"]; claude.Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("claude after a cancelled or failed sign-in = %+v, want still signed out", claude)
	}
}
