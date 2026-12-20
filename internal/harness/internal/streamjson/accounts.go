package streamjson

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	signInFlow  = "sign-in/"
	signOutFlow = "sign-out/"
)

var (
	login  = []string{"auth", "login"}
	logout = []string{"auth", "logout"}
)

// installClaude is Anthropic's install of Claude Code on macOS and Linux, as https://code.claude.com/docs/en/setup
// gives it on 2026-12-20.
const installClaude = "Install it as https://code.claude.com/docs/en/setup says: curl -fsSL https://claude.ai/install.sh | bash"

func (h *Harness) Provider(ctx context.Context, refresh bool) (protocol.ChatProvider, error) {
	if err := h.on(); err != nil {
		return protocol.ChatProvider{}, err
	}
	p := protocol.ChatProvider{ID: h.def.Harness.Provider.ID, Name: h.def.Harness.DisplayName, Kind: string(h.def.ID()), SignIn: []string{}}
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
	if found.Account.TokenSource != "" && found.Account.TokenSource != "none" {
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
	return h.inTerminal(signInFlow, login)
}

func (h *Harness) SignOut(context.Context) (*protocol.ChatSignIn, error) {
	out, err := h.inTerminal(signOutFlow, logout)
	if err != nil {
		return nil, err
	}
	return &out, nil
}

func (h *Harness) inTerminal(kind string, args []string) (protocol.ChatSignIn, error) {
	if err := h.on(); err != nil {
		return protocol.ChatSignIn{}, err
	}
	executable, err := h.executable()
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return protocol.ChatSignIn{}, err
	}
	return protocol.ChatSignIn{Provider: h.def.Harness.Provider.ID, Flow: kind + hex.EncodeToString(b), Phase: protocol.ChatSignInPhaseWaiting, Command: append([]string{executable}, args...)}, nil
}

func (h *Harness) SignInAnswer(ctx context.Context, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	if err := h.on(); err != nil {
		return protocol.ChatSignIn{}, err
	}
	name := h.def.Harness.DisplayName
	signingOut := strings.HasPrefix(flow, signOutFlow)
	what := "sign-in"
	if signingOut {
		what = "sign-out"
	}
	ended := protocol.ChatSignIn{Provider: h.def.Harness.Provider.ID, Flow: flow}
	switch {
	case answer.Cancel:
		ended.Phase = protocol.ChatSignInPhaseCancelled
		return ended, nil
	case answer.Exited == nil:
		return protocol.ChatSignIn{}, fmt.Errorf("a %s in a terminal ends with how its command exited", what)
	case !*answer.Exited:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(name+"'s "+what+" ended with an error")
		return ended, nil
	}
	executable, err := h.executable()
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	found, err := h.cli.Discover(ctx, executable)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	signedIn := found.Account.SignedIn()
	switch {
	case signingOut && signedIn:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(name+" still says you are signed in")
	case signingOut:
		ended.Phase = protocol.ChatSignInPhaseSignedOut
	case !signedIn:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(name+" still asks you to sign in")
	default:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseSucceeded, optional(found.Account.Label())
	}
	return ended, nil
}

var errNoDownload = errors.New("attn downloads no Claude Code")

func (h *Harness) Install(context.Context, bool) (protocol.ChatInstallResult, error) {
	if err := h.on(); err != nil {
		return protocol.ChatInstallResult{}, err
	}
	return protocol.ChatInstallResult{}, fmt.Errorf("%w. %s", errNoDownload, installClaude)
}

func (h *Harness) Remove(context.Context) error {
	if err := h.on(); err != nil {
		return err
	}
	return fmt.Errorf("%w, so attn removes none; the Claude Code installed on this machine is yours to remove", errNoDownload)
}

func (h *Harness) on() error {
	if !h.Enabled() {
		return chat.ErrOff
	}
	return nil
}

func optional(s string) *string {
	if s == "" {
		return nil
	}
	return &s
}
