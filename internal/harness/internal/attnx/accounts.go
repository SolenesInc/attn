package attnx

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/protocol"
)

type account struct {
	ChatGPT *struct {
		Email string `json:"email"`
		Ended bool   `json:"ended"`
	} `json:"chatgpt"`
}

func (a account) signedIn() bool { return a.ChatGPT != nil && !a.ChatGPT.Ended }

func (a account) ended() bool { return a.ChatGPT != nil && a.ChatGPT.Ended }

const signInEnded = "The sign-in with ChatGPT has ended"

func (h *Harness) account(ctx context.Context, refresh bool) (account, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.known != nil && !refresh {
		return *h.known, nil
	}
	executable, err := h.executable()
	if err != nil {
		return account{}, err
	}
	out, err := h.host.RunBinary(ctx, executable, "account")
	if err != nil {
		return account{}, err
	}
	var a account
	if err := json.Unmarshal(out, &a); err != nil {
		return account{}, fmt.Errorf("read the account of %s: %w", executable, err)
	}
	h.known = &a
	return a, nil
}

func (h *Harness) Provider(ctx context.Context, refresh bool) (protocol.ChatProvider, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatProvider{}, err
	}
	p := protocol.ChatProvider{ID: h.ProviderID(), Name: h.def.Harness.DisplayName, Kind: string(h.def.ID()), SignIn: []string{}}
	if health := h.Harness.Health(ctx); health.Installation == harness.Missing {
		p.Status, p.Message = protocol.ChatProviderStatusNotInstalled, &health.Reason
		return p, nil
	}
	a, err := h.account(ctx, refresh)
	if err != nil {
		p.Status, p.Message = protocol.ChatProviderStatusUnavailable, protocol.Ptr(err.Error())
		return p, nil
	}
	now := h.standing(a)
	p.SignIn, p.Status = []string{"terminal"}, now.Status
	if now.Label != "" {
		p.Account = &now.Label
	}
	nothingButEnded := a.ended() && now.Status == protocol.ChatProviderStatusSignedOut
	if nothingButEnded {
		p.Message = protocol.Ptr(signInEnded)
	}
	if a.signedIn() || nothingButEnded {
		p.CanSignOut = protocol.Ptr(true)
	}
	return p, nil
}

func (h *Harness) standing(a account) chat.Account {
	if a.signedIn() {
		return chat.Account{Status: protocol.ChatProviderStatusReady, Label: cmp.Or(a.ChatGPT.Email, "ChatGPT")}
	}
	var keys []string
	for _, p := range providers {
		if h.answers(p, a) {
			keys = append(keys, p.name+" API key")
		}
	}
	if len(keys) == 0 {
		return chat.Account{Status: protocol.ChatProviderStatusSignedOut}
	}
	label := strings.Join(keys, ", ")
	if a.ended() {
		label += ". " + signInEnded
	}
	return chat.Account{Status: protocol.ChatProviderStatusReady, Label: label}
}

func (h *Harness) SignIn(context.Context) (protocol.ChatSignIn, error) {
	return h.inTerminal(h.SignInWith, "sign-in")
}

func (h *Harness) SignOut(context.Context) (*protocol.ChatSignIn, error) {
	out, err := h.inTerminal(h.SignOutWith, "sign-out")
	if err != nil {
		return nil, err
	}
	return &out, nil
}

func (h *Harness) inTerminal(with func(...string) (protocol.ChatSignIn, error), command string) (protocol.ChatSignIn, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatSignIn{}, err
	}
	executable, err := h.executable()
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	return with(executable, command)
}

func (h *Harness) SignInAnswer(ctx context.Context, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	return h.TerminalEnded(ctx, flow, answer, func(ctx context.Context) (chat.Account, error) {
		a, err := h.account(ctx, true)
		if err != nil {
			return chat.Account{}, err
		}
		h.host.InvalidateModels(h.def.ID(), harness.Chat, "")
		if a.signedIn() {
			return h.standing(a), nil
		}
		return chat.Account{Status: protocol.ChatProviderStatusSignedOut}, nil
	})
}

var errNoDownload = errors.New("attn downloads no attnx yet: set attnx_chat_executable to a build of SolenesInc/attnx")

func (h *Harness) Install(context.Context, bool) (protocol.ChatInstallResult, error) {
	return protocol.ChatInstallResult{}, cmp.Or(h.Off(), errNoDownload)
}

func (h *Harness) Remove(context.Context) error { return cmp.Or(h.Off(), errNoDownload) }
