package harness

import (
	"context"

	"github.com/victorarias/attn/internal/protocol"
)

// Accounts is the optional part of a chat adapter whose agent the person installs and signs in to from attn, on the
// machine the harness runs on. A harness has one account on a machine.
type Accounts interface {
	// Providers are the account the harness's agent signs in to, and what it needs; refresh asks the agent again.
	Providers(ctx context.Context, refresh bool) ([]protocol.ChatProvider, error)
	// SignIn starts signing in and answers the sign-in once it shows what the person does or has ended.
	SignIn(ctx context.Context) (protocol.ChatSignIn, error)
	// SignInAnswer gives the sign-in the person's answer and answers the sign-in once it has ended.
	SignInAnswer(ctx context.Context, flow string, answer SignInAnswer) (protocol.ChatSignIn, error)
	// SignOut signs out, or answers the sign-out the person runs in a terminal, which ends as a sign-in does.
	SignOut(ctx context.Context) (*protocol.ChatSignIn, error)
	// Install installs the agent's program, or cancels the install running for it, and answers once it has ended.
	Install(ctx context.Context, cancel bool) (protocol.ChatInstallResult, error)
	// Remove deletes the agent's program that attn downloaded.
	Remove(ctx context.Context) error
}

// SignInAnswer is what the person did in a sign-in: how its terminal command ended, or a cancel. The zero answer only waits for the sign-in to end.
type SignInAnswer struct {
	Exited *bool
	Cancel bool
}
