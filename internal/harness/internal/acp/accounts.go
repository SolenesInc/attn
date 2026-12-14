package acp

import (
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/protocol"
)

// accounts holds what the agent last said of its sign-in, so a list that does not ask for a refresh starts no agent.
type accounts struct {
	mu     sync.Mutex
	probed *probed
}

// providerID names the agent's account: its provider's, or the harness's own for an agent that names no provider.
func (h *Harness) providerID() string { return cmp.Or(h.def.Provider.ID, string(h.def.ID)) }

// Providers is the agent as one account on this machine: whether it is installed, whether it says it is signed in,
// and what attn can do to its sign-in and to the program attn downloaded.
func (h *Harness) Providers(ctx context.Context, refresh bool) ([]protocol.ChatProvider, error) {
	if !h.enabled() {
		return nil, errOff
	}
	p := protocol.ChatProvider{ID: h.providerID(), Name: h.def.DisplayName, Kind: string(h.def.ID), SignIn: []string{}}
	if health := h.Health(ctx); health.Installation == harness.Missing {
		p.Status, p.Message = protocol.ChatProviderStatusNotInstalled, optional(health.Reason)
		if version, ok := h.downloadable(); ok {
			p.CanInstall, p.Version = protocol.Ptr(true), optional(version)
		}
		return []protocol.ChatProvider{p}, nil
	}
	if h.downloaded() {
		p.CanRemove = protocol.Ptr(true)
		p.Update = optional(h.update())
	}
	said, err := h.said(ctx, refresh)
	if err != nil {
		p.Status, p.Message = protocol.ChatProviderStatusUnavailable, optional(err.Error())
		return []protocol.ChatProvider{p}, nil
	}
	p.Version = optional(said.version)
	if _, _, ok := h.login(said); ok {
		p.SignIn = []string{"terminal"}
	}
	p.Status = h.status(said)
	if p.Status == protocol.ChatProviderStatusReady {
		p.Account = optional(said.signIn.account)
	}
	if h.def.Logout != nil && p.Status != protocol.ChatProviderStatusSignedOut {
		p.CanSignOut = protocol.Ptr(true)
	}
	return []protocol.ChatProvider{p}, nil
}

// status is how the agent stands by what it last said: signed out when it said so or refused a session, unconfirmed
// when it never says, else ready.
func (h *Harness) status(said probed) protocol.ChatProviderStatus {
	switch {
	case said.signIn.state == signedOut:
		return protocol.ChatProviderStatusSignedOut
	case said.signIn.state == signInUnknown && h.def.SignInUnconfirmed:
		return protocol.ChatProviderStatusUnconfirmed
	default:
		return protocol.ChatProviderStatusReady
	}
}

// said is what the agent last said of itself, asked again when refresh or when it never said.
func (h *Harness) said(ctx context.Context, refresh bool) (probed, error) {
	h.accounts.mu.Lock()
	defer h.accounts.mu.Unlock()
	if h.accounts.probed != nil && !refresh {
		return *h.accounts.probed, nil
	}
	p, err := h.probe(ctx)
	if err != nil {
		return probed{}, err
	}
	h.accounts.probed = &p
	return p, nil
}

// login is the agent's own sign-in: its first auth method of type terminal, as the agent's command with the method's
// args and env, else its definition's Login.
func (h *Harness) login(said probed) (acpdef.Terminal, map[string]string, bool) {
	if len(said.logins) > 0 {
		return acpdef.Terminal{Args: slices.Concat(h.def.Args, said.logins[0].Args)}, said.logins[0].Env, true
	}
	if h.def.Login != nil {
		return *h.def.Login, nil, true
	}
	return acpdef.Terminal{}, nil, false
}

const (
	signInFlow  = "sign-in/"
	signOutFlow = "sign-out/"
)

// SignIn starts the agent's own sign-in in a terminal the person types in, which the app opens on this machine.
func (h *Harness) SignIn(ctx context.Context, provider string) (protocol.ChatSignIn, error) {
	if err := h.ownProvider(provider); err != nil {
		return protocol.ChatSignIn{}, err
	}
	said, err := h.said(ctx, true)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	login, env, ok := h.login(said)
	if !ok {
		return protocol.ChatSignIn{}, fmt.Errorf("%s offers no sign-in attn can run in a terminal", h.def.DisplayName)
	}
	return h.inTerminal(provider, signInFlow, login, env)
}

// SignOut starts the agent's own sign-out in a terminal, which ends as a sign-in in a terminal does.
func (h *Harness) SignOut(_ context.Context, provider string) (*protocol.ChatSignIn, error) {
	if err := h.ownProvider(provider); err != nil {
		return nil, err
	}
	if h.def.Logout == nil {
		return nil, fmt.Errorf("%s has no sign-out attn can run", h.def.DisplayName)
	}
	out, err := h.inTerminal(provider, signOutFlow, *h.def.Logout, nil)
	if err != nil {
		return nil, err
	}
	return &out, nil
}

// inTerminal is command waiting in a terminal on this machine, with env, as a flow of kind.
func (h *Harness) inTerminal(provider, kind string, command acpdef.Terminal, env map[string]string) (protocol.ChatSignIn, error) {
	executable, err := h.terminalExecutable(command)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	flow, err := flowID(kind)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	in := protocol.ChatSignIn{Provider: provider, Flow: flow, Phase: protocol.ChatSignInPhaseWaiting, Command: append([]string{executable}, command.Args...)}
	if len(env) > 0 {
		in.Env = protocol.RecordString{}
		for k, v := range env {
			in.Env[k] = v
		}
	}
	if path, ok := h.ownPATH(executable, h.host.LoginEnv()); ok {
		if in.Env == nil {
			in.Env = protocol.RecordString{}
		}
		in.Env["PATH"] = path
	}
	return in, nil
}

// terminalExecutable is the program command runs: harness Of's, else the agent's, else Beside the agent's download.
func (h *Harness) terminalExecutable(command acpdef.Terminal) (string, error) {
	id, kind, exe := h.def.ID, harness.Chat, h.def.Executable
	if command.Of != "" {
		id, kind, exe = command.Of, harness.Terminal, command.Executable
	}
	executable, err := h.host.Executable(id, kind, exe, "")
	if err != nil && command.Beside != "" {
		beside := filepath.Join(filepath.Dir(harness.OwnProgram(h.host.DataDir(), h.def.ID, h.def.Executable)), command.Beside)
		if _, statErr := os.Stat(beside); statErr == nil {
			return beside, nil
		}
	}
	return executable, err
}

// SignInAnswer ends a sign-in or sign-out by how its terminal command ended, as the agent then says it is signed in or
// out.
func (h *Harness) SignInAnswer(ctx context.Context, provider, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	if err := h.ownProvider(provider); err != nil {
		return protocol.ChatSignIn{}, err
	}
	signingOut := strings.HasPrefix(flow, signOutFlow)
	what := "sign-in"
	if signingOut {
		what = "sign-out"
	}
	ended := protocol.ChatSignIn{Provider: provider, Flow: flow}
	switch {
	case answer.Cancel:
		ended.Phase = protocol.ChatSignInPhaseCancelled
		return ended, nil
	case answer.Exited == nil:
		return protocol.ChatSignIn{}, fmt.Errorf("a %s in a terminal ends with how its command exited", what)
	case !*answer.Exited:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.DisplayName+"'s "+what+" ended with an error")
		return ended, nil
	}
	said, err := h.said(ctx, true)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	status := h.status(said)
	switch {
	case signingOut && status == protocol.ChatProviderStatusReady:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.DisplayName+" still says you are signed in")
	case signingOut:
		ended.Phase = protocol.ChatSignInPhaseSignedOut
	case status == protocol.ChatProviderStatusSignedOut:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.DisplayName+" still asks you to sign in")
	default:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseSucceeded, optional(said.signIn.account)
	}
	return ended, nil
}

func (h *Harness) ownProvider(provider string) error {
	if !h.enabled() {
		return errOff
	}
	if provider != h.providerID() {
		return fmt.Errorf("%s signs in to %s, not %q", h.def.DisplayName, h.providerID(), provider)
	}
	return nil
}

func flowID(kind string) (string, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return kind + hex.EncodeToString(b), nil
}
