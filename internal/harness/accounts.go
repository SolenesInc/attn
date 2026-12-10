package harness

import (
	"context"

	"github.com/victorarias/attn/internal/protocol"
)

// Accounts is the optional part of a chat harness whose agent the person installs and signs in to from attn, on the
// machine the harness runs on.
type Accounts interface {
	// Providers are the accounts the harness's agent signs in to, and what each needs; refresh asks the agent again.
	Providers(ctx context.Context, refresh bool) ([]protocol.ChatProvider, error)
	// SignIn starts signing in to provider and answers the sign-in once it shows what the person does or has ended.
	SignIn(ctx context.Context, provider string) (protocol.ChatSignIn, error)
	// SignInAnswer gives the sign-in the person's answer and answers the sign-in once it has ended.
	SignInAnswer(ctx context.Context, provider, flow string, answer SignInAnswer) (protocol.ChatSignIn, error)
	// SignOut signs out of provider, or answers the sign-out the person runs in a terminal, which ends as a sign-in does.
	SignOut(ctx context.Context, provider string) (*protocol.ChatSignIn, error)
	// Install installs provider's program, or cancels the install running for it, and answers once it has ended.
	Install(ctx context.Context, provider string, cancel bool) (protocol.ChatInstallResult, error)
	// Remove deletes provider's program that attn downloaded.
	Remove(ctx context.Context, provider string) error
}

// SignInAnswer is what the person did in a sign-in: how its terminal command ended, the code or address they pasted,
// or a cancel. The zero answer only waits for the sign-in to end.
type SignInAnswer struct {
	Exited *bool
	Pasted *string
	Cancel bool
}
