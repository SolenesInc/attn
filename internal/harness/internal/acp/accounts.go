package acp

import (
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"sync"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

// accounts holds what the agent last said of its sign-in, so a list that does not ask for a refresh starts no agent.
type accounts struct {
	mu     sync.Mutex
	probed *probed
}

// providerID names the agent's account: its provider's, or the harness's own for an agent that names no provider.
func (h *Harness) providerID() string { return cmp.Or(h.def.Provider.ID, string(h.def.ID)) }

// Providers is the agent as one account on this machine: whether it is installed, and whether it says it is signed in.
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
	said, err := h.said(ctx, refresh)
	if err != nil {
		p.Status, p.Message = protocol.ChatProviderStatusUnavailable, optional(err.Error())
		return []protocol.ChatProvider{p}, nil
	}
	p.Version = optional(said.version)
	if _, ok := h.login(said); ok {
		p.SignIn = []string{"terminal"}
	}
	switch said.signIn.state {
	case signedOut:
		p.Status = protocol.ChatProviderStatusSignedOut
	default:
		p.Status, p.Account = protocol.ChatProviderStatusReady, optional(said.signIn.account)
	}
	return []protocol.ChatProvider{p}, nil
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

// login is the agent's own sign-in command, run in a terminal on this machine: its first auth method of type terminal,
// as the agent's command with the method's args, else its definition's Login.
func (h *Harness) login(said probed) (command []string, ok bool) {
	if len(said.logins) > 0 {
		return slices.Concat(h.def.Args, said.logins[0].Args), true
	}
	if h.def.Login != nil {
		return h.def.Login.Args, true
	}
	return nil, false
}

// SignIn starts the agent's own sign-in in a terminal the person types in, which the app opens on this machine.
func (h *Harness) SignIn(ctx context.Context, provider string) (protocol.ChatSignIn, error) {
	if err := h.ownProvider(provider); err != nil {
		return protocol.ChatSignIn{}, err
	}
	said, err := h.said(ctx, true)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	args, ok := h.login(said)
	if !ok {
		return protocol.ChatSignIn{}, fmt.Errorf("%s offers no sign-in attn can run in a terminal", h.def.DisplayName)
	}
	facts := h.Facts()
	if login := h.def.Login; len(said.logins) == 0 && login.Of != "" {
		facts = harness.Facts{ID: login.Of, Executable: login.Executable}
	}
	executable, err := h.host.Executable(facts, "")
	if login := h.def.Login; err != nil && login != nil && login.Beside != "" {
		beside := filepath.Join(filepath.Dir(harness.OwnProgram(h.host.DataDir(), h.Facts())), login.Beside)
		if _, statErr := os.Stat(beside); statErr == nil {
			executable, err = beside, nil
		}
	}
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	flow, err := flowID()
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	in := protocol.ChatSignIn{Provider: provider, Flow: flow, Phase: protocol.ChatSignInPhaseWaiting, Command: append([]string{executable}, args...)}
	if len(said.logins) > 0 && len(said.logins[0].Env) > 0 {
		in.Env = protocol.RecordString{}
		for k, v := range said.logins[0].Env {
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

// SignInAnswer ends the sign-in by how its terminal command ended, as the agent then says it is signed in or out.
func (h *Harness) SignInAnswer(ctx context.Context, provider, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	if err := h.ownProvider(provider); err != nil {
		return protocol.ChatSignIn{}, err
	}
	ended := protocol.ChatSignIn{Provider: provider, Flow: flow}
	switch {
	case answer.Cancel:
		ended.Phase = protocol.ChatSignInPhaseCancelled
		return ended, nil
	case answer.Exited == nil:
		return protocol.ChatSignIn{}, errors.New("a sign-in in a terminal ends with how its command exited")
	case !*answer.Exited:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.DisplayName+"'s sign-in ended with an error")
		return ended, nil
	}
	said, err := h.said(ctx, true)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	switch said.signIn.state {
	case signedOut:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.DisplayName+" still asks you to sign in")
	default:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseSucceeded, optional(said.signIn.account)
	}
	return ended, nil
}

func (h *Harness) SignOut(context.Context, string) error {
	return fmt.Errorf("attn cannot sign out of %s; sign out with its own command", h.def.DisplayName)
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

func flowID() (string, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return "sign-in/" + hex.EncodeToString(b), nil
}
