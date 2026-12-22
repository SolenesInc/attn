package chat

import (
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	signInFlow  = "sign-in/"
	signOutFlow = "sign-out/"
)

type Account struct {
	Status protocol.ChatProviderStatus
	Label  string
}

func (h *Harness) ProviderID() string {
	return cmp.Or(h.def.Harness.Provider.ID, string(h.def.ID()))
}

func (h *Harness) SignInWith(command ...string) (protocol.ChatSignIn, error) {
	return h.inTerminal(signInFlow, command)
}

func (h *Harness) SignOutWith(command ...string) (protocol.ChatSignIn, error) {
	return h.inTerminal(signOutFlow, command)
}

func (h *Harness) inTerminal(kind string, command []string) (protocol.ChatSignIn, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return protocol.ChatSignIn{}, err
	}
	return protocol.ChatSignIn{Provider: h.ProviderID(), Flow: kind + hex.EncodeToString(b), Phase: protocol.ChatSignInPhaseWaiting, Command: command}, nil
}

func (h *Harness) TerminalEnded(ctx context.Context, flow string, answer harness.SignInAnswer, account func(context.Context) (Account, error)) (protocol.ChatSignIn, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatSignIn{}, err
	}
	name := h.def.Harness.DisplayName
	signingOut := strings.HasPrefix(flow, signOutFlow)
	what := "sign-in"
	if signingOut {
		what = "sign-out"
	}
	ended := protocol.ChatSignIn{Provider: h.ProviderID(), Flow: flow}
	failed := func(why string) (protocol.ChatSignIn, error) {
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, protocol.Ptr(why)
		return ended, nil
	}
	switch {
	case answer.Cancel:
		ended.Phase = protocol.ChatSignInPhaseCancelled
		return ended, nil
	case answer.Exited == nil:
		return protocol.ChatSignIn{}, fmt.Errorf("a %s in a terminal ends with how its command exited", what)
	case !*answer.Exited:
		return failed(name + "'s " + what + " ended with an error")
	}
	now, err := account(ctx)
	switch {
	case err != nil:
		return protocol.ChatSignIn{}, err
	case signingOut && now.Status == protocol.ChatProviderStatusReady:
		return failed(name + " still says you are signed in")
	case signingOut:
		ended.Phase = protocol.ChatSignInPhaseSignedOut
	case now.Status == protocol.ChatProviderStatusSignedOut:
		return failed(name + " still asks you to sign in")
	default:
		ended.Phase = protocol.ChatSignInPhaseSucceeded
		if now.Label != "" {
			ended.Message = &now.Label
		}
	}
	return ended, nil
}
