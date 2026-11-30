package appserver

import (
	"context"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/protocol"
)

type serverProvider struct {
	ID     string   `json:"id"`
	Driver string   `json:"driver"`
	SignIn []string `json:"signIn"`
	Health struct {
		Status  protocol.ChatProviderStatus `json:"status"`
		Version string                      `json:"version"`
		Account string                      `json:"account"`
		Message string                      `json:"message"`
	} `json:"health"`
}

type authState struct {
	Provider    string                   `json:"provider"`
	Flow        string                   `json:"flow"`
	Phase       protocol.ChatSignInPhase `json:"phase"`
	Message     string                   `json:"message"`
	Interaction *struct {
		Tag     string                `json:"_tag"`
		URL     string                `json:"url"`
		Code    string                `json:"code"`
		Command []string              `json:"command"`
		Env     protocol.RecordString `json:"env"`
	} `json:"interaction"`
}

func (s authState) ended() bool {
	switch s.Phase {
	case protocol.ChatSignInPhaseStarting, protocol.ChatSignInPhaseWaiting, protocol.ChatSignInPhaseVerifying:
		return false
	}
	return true
}

func (s authState) signIn() protocol.ChatSignIn {
	in := protocol.ChatSignIn{Provider: s.Provider, Flow: s.Flow, Phase: s.Phase, Message: optional(s.Message)}
	if i := s.Interaction; i != nil {
		in.URL, in.Code = optional(i.URL), optional(i.Code)
		if i.Tag == "terminal" {
			in.Command, in.Env = i.Command, i.Env
		}
	}
	return in
}

func optional(s string) *string {
	if s == "" {
		return nil
	}
	return &s
}

func (c *Client) accounts(agent string) (*Link, error) {
	l := c.Link(agent)
	if l == nil {
		return nil, fmt.Errorf("%s has no server on this machine", agent)
	}
	if !l.Can(AbilityAccounts) {
		return nil, fmt.Errorf("the %s server does not sign in to providers", l.b.name)
	}
	return l, nil
}

// ChatProviders lists the providers of agent's server and what each needs; refresh rereads what the server caches.
func (c *Client) ChatProviders(ctx context.Context, agent string, refresh bool) ([]protocol.ChatProvider, error) {
	l, err := c.accounts(agent)
	if err != nil {
		return nil, err
	}
	var listed []serverProvider
	if err := l.Call(ctx, "providers/list", RefreshParams(refresh), &listed); err != nil {
		return nil, err
	}
	providers := make([]protocol.ChatProvider, len(listed))
	for i, p := range listed {
		providers[i] = protocol.ChatProvider{ID: p.ID, Kind: p.Driver, Status: p.Health.Status, Account: optional(p.Health.Account), Version: optional(p.Health.Version), Message: optional(p.Health.Message), SignIn: append([]string{}, p.SignIn...)}
	}
	return providers, nil
}

// ChatSignIn starts signing in to provider, in the way the server prefers, or answers the sign-in already running.
func (c *Client) ChatSignIn(ctx context.Context, agent, provider string) (protocol.ChatSignIn, error) {
	l, err := c.accounts(agent)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	var state authState
	err = l.Call(ctx, "auth/start", map[string]any{"provider": provider}, &state)
	return state.signIn(), err
}

// ChatSignInAnswer tells the sign-in how its terminal ended, or cancels it, and answers the sign-in once it has ended.
func (c *Client) ChatSignInAnswer(ctx context.Context, agent, provider, flow string, exited *bool, cancel bool) (protocol.ChatSignIn, error) {
	l, err := c.accounts(agent)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	switch {
	case cancel:
		err = l.Call(ctx, "auth/cancel", map[string]any{"provider": provider, "flow": flow}, nil)
	case exited != nil:
		err = l.Call(ctx, "auth/respond", map[string]any{"provider": provider, "flow": flow, "response": map[string]any{"_tag": "terminal_exited", "success": *exited}}, nil)
	}
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	return l.signInEnd(ctx, provider, flow)
}

func (l *Link) signInEnd(ctx context.Context, provider, flow string) (protocol.ChatSignIn, error) {
	ctx, stop := context.WithCancel(ctx)
	defer stop()
	var end *authState
	err := l.stream(ctx, "auth/watch", nil, func(item json.RawMessage) {
		var state authState
		if end == nil && json.Unmarshal(item, &state) == nil && state.Provider == provider && state.Flow == flow && state.ended() {
			end = &state
			stop()
		}
	})
	if end != nil {
		return end.signIn(), nil
	}
	if err == nil {
		err = fmt.Errorf("the %s server ended its sign-in watch before %s's sign-in ended", l.b.name, provider)
	}
	return protocol.ChatSignIn{}, err
}

// ChatSignOut signs out of provider.
func (c *Client) ChatSignOut(ctx context.Context, agent, provider string) error {
	l, err := c.accounts(agent)
	if err != nil {
		return err
	}
	return l.Call(ctx, "auth/logout", map[string]any{"provider": provider}, nil)
}
