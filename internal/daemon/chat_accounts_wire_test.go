package daemon_test

import (
	"slices"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func chatProviders(app *testworld.Peer, msg protocol.Placed, request string) map[string]protocol.ChatProvider {
	app.T.Helper()
	answer := testworld.Request(app, msg, protocol.EventChatProvidersResult, func(r protocol.ChatProvidersResultMessage) bool { return r.RequestID == request })
	if !answer.Success {
		app.T.Fatalf("%s: %s", msg.CommandName(), protocol.Deref(answer.Error))
	}
	providers := map[string]protocol.ChatProvider{}
	for _, p := range answer.Providers {
		providers[p.ID] = p
	}
	return providers
}

func listChatProviders(app *testworld.Peer) map[string]protocol.ChatProvider {
	app.T.Helper()
	request := uuid.NewString()
	return chatProviders(app, protocol.ChatProvidersMessage{Cmd: protocol.CmdChatProviders, RequestID: request, Agent: "sigma", Refresh: protocol.Ptr(true)}, request)
}

func signIn(app *testworld.Peer, msg protocol.Placed, request string) protocol.ChatSignInResultMessage {
	app.T.Helper()
	return testworld.Request(app, msg, protocol.EventChatSignInResult, func(r protocol.ChatSignInResultMessage) bool { return r.RequestID == request })
}

func startSignIn(app *testworld.Peer, provider string) protocol.ChatSignInResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return signIn(app, protocol.ChatSignInMessage{Cmd: protocol.CmdChatSignIn, RequestID: request, Agent: "sigma", Provider: provider}, request)
}

func answerSignIn(app *testworld.Peer, provider, flow string, exited *bool, cancel bool) protocol.ChatSignIn {
	app.T.Helper()
	request := uuid.NewString()
	answer := signIn(app, protocol.ChatSignInAnswerMessage{Cmd: protocol.CmdChatSignInAnswer, RequestID: request, Agent: "sigma", Provider: provider, Flow: flow, Exited: exited, Cancel: &cancel}, request)
	if !answer.Success || answer.SignIn == nil {
		app.T.Fatalf("answering %s's sign-in: %s", provider, protocol.Deref(answer.Error))
	}
	return *answer.SignIn
}

const chatAccount = "you@example.com · Claude Max"

func chatAccountsWorld(t *testing.T) *testworld.Peer {
	w := newWorld(t, fakeagent.Sigma)
	w.ServeProvidersAtNextBoot(
		fakeagent.ServerProvider{ID: "claude", Status: "signed_out", Models: sigmaClaudeModels, SignIn: []string{"terminal"}, Account: chatAccount},
		fakeagent.ServerProvider{ID: "agy", Status: "signed_out", Models: sigmaChatGPTModels},
	)
	return w.App()
}

func TestAChatProviderSignsInThroughItsTerminalCommandAndSignsOut(t *testing.T) {
	app := chatAccountsWorld(t)
	providers := listChatProviders(app)
	if claude := providers["claude"]; claude.Status != protocol.ChatProviderStatusSignedOut || !slices.Equal(claude.SignIn, []string{"terminal"}) {
		t.Fatalf("claude before signing in = %+v, want signed out and signing in in a terminal", claude)
	}

	started := startSignIn(app, "claude")
	if !started.Success || started.SignIn.Phase != protocol.ChatSignInPhaseWaiting || !slices.Equal(started.SignIn.Command, []string{"claude", "auth", "login"}) {
		t.Fatalf("starting claude's sign-in answered %+v (%s), want it waiting on its terminal command", started.SignIn, protocol.Deref(started.Error))
	}
	again := startSignIn(app, "claude")
	if !again.Success || again.SignIn.Flow != started.SignIn.Flow {
		t.Fatalf("starting claude's sign-in again answered flow %+v, want the one already running, %s", again.SignIn, started.SignIn.Flow)
	}

	ended := answerSignIn(app, "claude", started.SignIn.Flow, protocol.Ptr(true), false)
	if ended.Phase != protocol.ChatSignInPhaseSucceeded || protocol.Deref(ended.Message) != chatAccount {
		t.Fatalf("after its terminal exited 0, claude's sign-in = %+v, want it succeeded as %q", ended, chatAccount)
	}
	if claude := listChatProviders(app)["claude"]; claude.Status != protocol.ChatProviderStatusReady || protocol.Deref(claude.Account) != chatAccount {
		t.Fatalf("claude after signing in = %+v, want ready as %q", claude, chatAccount)
	}

	request := uuid.NewString()
	after := chatProviders(app, protocol.ChatSignOutMessage{Cmd: protocol.CmdChatSignOut, RequestID: request, Agent: "sigma", Provider: "claude"}, request)
	if after["claude"].Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("claude after signing out = %+v, want signed out", after["claude"])
	}
}

func TestACancelledOrFailedSignInLeavesTheProviderSignedOut(t *testing.T) {
	app := chatAccountsWorld(t)
	cancelled := startSignIn(app, "claude")
	if ended := answerSignIn(app, "claude", cancelled.SignIn.Flow, nil, true); ended.Phase != protocol.ChatSignInPhaseCancelled {
		t.Fatalf("a cancelled sign-in ended %+v, want cancelled", ended)
	}
	failed := startSignIn(app, "claude")
	if failed.SignIn.Flow == cancelled.SignIn.Flow {
		t.Fatal("a sign-in after a cancelled one answered the cancelled flow")
	}
	if ended := answerSignIn(app, "claude", failed.SignIn.Flow, protocol.Ptr(false), false); ended.Phase != protocol.ChatSignInPhaseFailed {
		t.Fatalf("a sign-in whose terminal failed ended %+v, want failed", ended)
	}
	if claude := listChatProviders(app)["claude"]; claude.Status != protocol.ChatProviderStatusSignedOut {
		t.Fatalf("claude after a cancelled and a failed sign-in = %+v, want still signed out", claude)
	}
	if refused := startSignIn(app, "agy"); refused.Success {
		t.Fatalf("starting a sign-in to agy, which signs in by itself, answered %+v, want it refused", refused.SignIn)
	}
}
