package acp

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"slices"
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

func (h *Harness) Provider(ctx context.Context, refresh bool) (protocol.ChatProvider, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatProvider{}, err
	}
	p := protocol.ChatProvider{ID: h.ProviderID(), Name: h.def.Harness.DisplayName, Kind: string(h.def.ID()), SignIn: []string{}}
	if health := h.Health(ctx); health.Installation == harness.Missing {
		p.Status, p.Message = protocol.ChatProviderStatusNotInstalled, optional(health.Reason)
		if version, ok := h.program.Downloadable(ctx); ok {
			p.CanInstall, p.Version = protocol.Ptr(true), optional(version)
		}
		return p, nil
	}
	if h.program.Downloaded() {
		p.CanRemove = protocol.Ptr(true)
		p.Update = optional(h.program.Newer(ctx))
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

func (h *Harness) SignIn(ctx context.Context) (protocol.ChatSignIn, error) {
	if err := h.Off(); err != nil {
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
	return h.inTerminal(h.SignInWith, login, env)
}

func (h *Harness) SignOut(_ context.Context) (*protocol.ChatSignIn, error) {
	if err := h.Off(); err != nil {
		return nil, err
	}
	if h.def.Logout == nil {
		return nil, fmt.Errorf("%s has no sign-out attn can run", h.def.Harness.DisplayName)
	}
	out, err := h.inTerminal(h.SignOutWith, *h.def.Logout, nil)
	if err != nil {
		return nil, err
	}
	return &out, nil
}

func (h *Harness) inTerminal(with func(...string) (protocol.ChatSignIn, error), command chatdef.Terminal, env map[string]string) (protocol.ChatSignIn, error) {
	executable, err := h.terminalExecutable(command)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	in, err := with(append([]string{executable}, command.Args...)...)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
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
	return h.TerminalEnded(ctx, flow, answer, func(ctx context.Context) (chat.Account, error) {
		said, err := h.said(ctx, true)
		return chat.Account{Status: h.status(said), Label: said.signIn.account}, err
	})
}
