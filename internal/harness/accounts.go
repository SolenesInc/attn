package harness

import (
	"context"

	"github.com/victorarias/attn/internal/protocol"
)

type Accounts interface {
	Provider(ctx context.Context, refresh bool) (protocol.ChatProvider, error)
	SignIn(ctx context.Context) (protocol.ChatSignIn, error)
	SignInAnswer(ctx context.Context, flow string, answer SignInAnswer) (protocol.ChatSignIn, error)
	SignOut(ctx context.Context) (*protocol.ChatSignIn, error)
	Install(ctx context.Context, cancel bool) (protocol.ChatInstallResult, error)
	Remove(ctx context.Context) error
}

type SignInAnswer struct {
	Exited *bool
	Cancel bool
}
