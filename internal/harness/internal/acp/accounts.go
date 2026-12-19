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
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/protocol"
)

type accounts struct {
	mu     sync.Mutex
	probed *probed
}

func (h *Harness) providerID() string { return cmp.Or(h.def.Harness.Provider.ID, string(h.def.ID())) }

func (h *Harness) Provider(ctx context.Context, refresh bool) (protocol.ChatProvider, error) {
	if !h.Enabled() {
		return protocol.ChatProvider{}, chat.ErrOff
	}
	p := protocol.ChatProvider{ID: h.providerID(), Name: h.def.Harness.DisplayName, Kind: string(h.def.ID()), SignIn: []string{}}
	if health := h.Health(ctx); health.Installation == harness.Missing {
		p.Status, p.Message = protocol.ChatProviderStatusNotInstalled, optional(health.Reason)
		if version, ok := h.downloadable(); ok {
			p.CanInstall, p.Version = protocol.Ptr(true), optional(version)
		}
		return p, nil
	}
	if h.downloaded() {
		p.CanRemove = protocol.Ptr(true)
		p.Update = optional(h.update())
	}
	said, err := h.said(ctx, refresh)
	if err != nil {
		p.Status, p.Message = protocol.ChatProviderStatusUnavailable, optional(err.Error())
		return p, nil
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
	return p, nil
}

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

func (h *Harness) login(said probed) (chatdef.Terminal, map[string]string, bool) {
	if len(said.logins) > 0 {
		return chatdef.Terminal{Args: slices.Concat(h.def.Args, said.logins[0].Args)}, said.logins[0].Env, true
	}
	if h.def.Login != nil {
		return *h.def.Login, nil, true
	}
	return chatdef.Terminal{}, nil, false
}

const (
	signInFlow  = "sign-in/"
	signOutFlow = "sign-out/"
)

func (h *Harness) SignIn(ctx context.Context) (protocol.ChatSignIn, error) {
	if err := h.on(); err != nil {
		return protocol.ChatSignIn{}, err
	}
	said, err := h.said(ctx, true)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	login, env, ok := h.login(said)
	if !ok {
		return protocol.ChatSignIn{}, fmt.Errorf("%s offers no sign-in attn can run in a terminal", h.def.Harness.DisplayName)
	}
	return h.inTerminal(signInFlow, login, env)
}

func (h *Harness) SignOut(_ context.Context) (*protocol.ChatSignIn, error) {
	if err := h.on(); err != nil {
		return nil, err
	}
	if h.def.Logout == nil {
		return nil, fmt.Errorf("%s has no sign-out attn can run", h.def.Harness.DisplayName)
	}
	out, err := h.inTerminal(signOutFlow, *h.def.Logout, nil)
	if err != nil {
		return nil, err
	}
	return &out, nil
}

func (h *Harness) inTerminal(kind string, command chatdef.Terminal, env map[string]string) (protocol.ChatSignIn, error) {
	executable, err := h.terminalExecutable(command)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	flow, err := flowID(kind)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	in := protocol.ChatSignIn{Provider: h.providerID(), Flow: flow, Phase: protocol.ChatSignInPhaseWaiting, Command: append([]string{executable}, command.Args...)}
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

func (h *Harness) terminalExecutable(command chatdef.Terminal) (string, error) {
	kind, exe := harness.Chat, h.def.Executable
	if command.OfTerminal && h.terminal != nil {
		kind, exe = harness.Terminal, h.terminal.Facts().Executable
	}
	executable, err := h.host.Executable(h.def.ID(), kind, exe, "")
	if err != nil && command.Beside != "" {
		beside := filepath.Join(filepath.Dir(harness.OwnProgram(h.host.DataDir(), h.def.ID(), harness.Chat, h.def.Executable)), command.Beside)
		if _, statErr := os.Stat(beside); statErr == nil {
			return beside, nil
		}
	}
	return executable, err
}

func (h *Harness) SignInAnswer(ctx context.Context, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	if err := h.on(); err != nil {
		return protocol.ChatSignIn{}, err
	}
	signingOut := strings.HasPrefix(flow, signOutFlow)
	what := "sign-in"
	if signingOut {
		what = "sign-out"
	}
	ended := protocol.ChatSignIn{Provider: h.providerID(), Flow: flow}
	switch {
	case answer.Cancel:
		ended.Phase = protocol.ChatSignInPhaseCancelled
		return ended, nil
	case answer.Exited == nil:
		return protocol.ChatSignIn{}, fmt.Errorf("a %s in a terminal ends with how its command exited", what)
	case !*answer.Exited:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.Harness.DisplayName+"'s "+what+" ended with an error")
		return ended, nil
	}
	said, err := h.said(ctx, true)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	status := h.status(said)
	switch {
	case signingOut && status == protocol.ChatProviderStatusReady:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.Harness.DisplayName+" still says you are signed in")
	case signingOut:
		ended.Phase = protocol.ChatSignInPhaseSignedOut
	case status == protocol.ChatProviderStatusSignedOut:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseFailed, optional(h.def.Harness.DisplayName+" still asks you to sign in")
	default:
		ended.Phase, ended.Message = protocol.ChatSignInPhaseSucceeded, optional(said.signIn.account)
	}
	return ended, nil
}

func (h *Harness) on() error {
	if !h.Enabled() {
		return chat.ErrOff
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
