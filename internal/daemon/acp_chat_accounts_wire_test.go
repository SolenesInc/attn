package daemon_test

import (
	"os/exec"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAChatAgentSignsInThroughItsOwnLoginInATerminalAndThenSaysWhoItIs(t *testing.T) {
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	w.SignOutOfACP()

	claude := testworld.ChatProviders(app, "", string(fakeagent.ClaudeChat))["claude"]
	if claude.Status != protocol.ChatProviderStatusSignedOut || !slices.Equal(claude.SignIn, []string{"terminal"}) {
		t.Fatalf("a signed-out Claude chat lists as %+v; want signed_out, signing in in a terminal", claude)
	}

	started := testworld.StartChatSignIn(app, "", string(fakeagent.ClaudeChat), "claude")
	signIn := started.SignIn
	if !started.Success || signIn.Phase != protocol.ChatSignInPhaseWaiting || len(signIn.Command) == 0 || !slices.Equal(signIn.Command[1:], fakeagent.ACPLogin) {
		t.Fatalf("starting the sign-in answered %+v %q; want it waiting on the agent's own login %q", signIn, protocol.Deref(started.Error), fakeagent.ACPLogin)
	}
	if out, err := exec.Command(signIn.Command[0], signIn.Command[1:]...).CombinedOutput(); err != nil {
		t.Fatalf("the person's terminal ran %q: %v: %s", signIn.Command, err, out)
	}
	ended := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Agent: string(fakeagent.ClaudeChat), Provider: "claude", Flow: signIn.Flow, Exited: protocol.Ptr(true)})
	if !ended.Success || ended.SignIn.Phase != protocol.ChatSignInPhaseSucceeded || protocol.Deref(ended.SignIn.Message) != fakeagent.ACPAccount {
		t.Fatalf("the sign-in ended as %+v %q; want it succeeded as %q", ended.SignIn, protocol.Deref(ended.Error), fakeagent.ACPAccount)
	}

	claude = testworld.ChatProviders(app, "", string(fakeagent.ClaudeChat))["claude"]
	if claude.Status != protocol.ChatProviderStatusReady || protocol.Deref(claude.Account) != fakeagent.ACPAccount {
		t.Fatalf("after the sign-in Claude lists as %+v; want ready as %q", claude, fakeagent.ACPAccount)
	}
}
