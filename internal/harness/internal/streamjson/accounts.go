package streamjson

import (
	"context"
	"errors"
	"fmt"
	"os"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/protocol"
)

var (
	login  = []string{"auth", "login"}
	logout = []string{"auth", "logout"}
)

// installClaude is Anthropic's install of Claude Code on macOS and Linux, as https://code.claude.com/docs/en/setup
// gives it on 2026-12-20.
const installClaude = "Install it as https://code.claude.com/docs/en/setup says: curl -fsSL https://claude.ai/install.sh | bash"

func (h *Harness) Provider(ctx context.Context, refresh bool) (protocol.ChatProvider, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatProvider{}, err
	}
	p := protocol.ChatProvider{ID: h.ProviderID(), Name: h.def.Harness.DisplayName, Kind: string(h.def.ID()), SignIn: []string{}}
	health := h.Harness.Health(ctx)
	if health.Installation == harness.Missing {
		p.Status, p.Message = protocol.ChatProviderStatusNotInstalled, optional(h.notInstalled())
		return p, nil
	}
	found, err := h.found(ctx, health.Executable, refresh)
	p.Version, p.Message = optional(found.Version), optional(found.Health())
	if err != nil {
		p.Status = protocol.ChatProviderStatusUnavailable
		if p.Message == nil {
			p.Message = optional(err.Error())
		}
		return p, nil
	}
	p.SignIn = []string{"terminal"}
	p.Status = status(found.Account)
	if p.Status == protocol.ChatProviderStatusReady {
		p.Account = optional(found.Account.Label())
	}
	if found.Account.SignsOut() {
		p.CanSignOut = protocol.Ptr(true)
	}
	return p, nil
}

func status(a claude.Account) protocol.ChatProviderStatus {
	if a.SignedIn() {
		return protocol.ChatProviderStatusReady
	}
	return protocol.ChatProviderStatusSignedOut
}

func (h *Harness) found(ctx context.Context, executable string, refresh bool) (claude.Found, error) {
	if found, ok := h.cli.Found(executable); ok && !refresh {
		return found, found.Err
	}
	return h.cli.Discover(ctx, executable)
}

func (h *Harness) notInstalled() string {
	machine, err := os.Hostname()
	if err != nil || machine == "" {
		machine = "this machine"
	}
	return fmt.Sprintf("%s is not installed on %s. %s", h.def.Harness.DisplayName, machine, installClaude)
}

func (h *Harness) SignIn(context.Context) (protocol.ChatSignIn, error) {
	return h.inTerminal(h.SignInWith, login)
}

func (h *Harness) SignOut(context.Context) (*protocol.ChatSignIn, error) {
	out, err := h.inTerminal(h.SignOutWith, logout)
	if err != nil {
		return nil, err
	}
	return &out, nil
}

func (h *Harness) inTerminal(with func(...string) (protocol.ChatSignIn, error), args []string) (protocol.ChatSignIn, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatSignIn{}, err
	}
	executable, err := h.executable()
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	return with(append([]string{executable}, args...)...)
}

func (h *Harness) SignInAnswer(ctx context.Context, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	return h.TerminalEnded(ctx, flow, answer, func(ctx context.Context) (chat.Account, error) {
		executable, err := h.executable()
		if err != nil {
			return chat.Account{}, err
		}
		found, err := h.cli.Discover(ctx, executable)
		return chat.Account{Status: status(found.Account), Label: found.Account.Label()}, err
	})
}

var errNoDownload = errors.New("attn downloads no Claude Code")

func (h *Harness) Install(context.Context, bool) (protocol.ChatInstallResult, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatInstallResult{}, err
	}
	return protocol.ChatInstallResult{}, fmt.Errorf("%w. %s", errNoDownload, installClaude)
}

func (h *Harness) Remove(context.Context) error {
	if err := h.Off(); err != nil {
		return err
	}
	return fmt.Errorf("%w, so attn removes none; the Claude Code installed on this machine is yours to remove", errNoDownload)
}

func optional(s string) *string {
	if s == "" {
		return nil
	}
	return &s
}
