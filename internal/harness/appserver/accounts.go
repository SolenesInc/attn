package appserver

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/effectrpc"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

type serverProvider struct {
	ID        string   `json:"id"`
	Name      string   `json:"name"`
	Driver    string   `json:"driver"`
	SignIn    []string `json:"signIn"`
	Ephemeral *bool    `json:"ephemeral"`
	Health    struct {
		Status     protocol.ChatProviderStatus `json:"status"`
		CanInstall bool                        `json:"canInstall"`
		Version    string                      `json:"version"`
		Account    string                      `json:"account"`
		Message    string                      `json:"message"`
	} `json:"health"`
}

func (p serverProvider) provider() protocol.ChatProvider {
	provider := protocol.ChatProvider{ID: p.ID, Name: p.Name, Kind: p.Driver, Status: p.Health.Status, Account: optional(p.Health.Account), Version: optional(p.Health.Version), Message: optional(p.Health.Message), SignIn: append([]string{}, p.SignIn...), OneShot: p.Ephemeral}
	if p.Health.CanInstall {
		provider.CanInstall = protocol.Ptr(true)
	}
	return provider
}

type authState struct {
	Provider    string                   `json:"provider"`
	Flow        string                   `json:"flow"`
	Phase       protocol.ChatSignInPhase `json:"phase"`
	Message     string                   `json:"message"`
	Interaction *struct {
		Tag     string                `json:"_tag"`
		URL     string                `json:"url"`
		Command []string              `json:"command"`
		Env     protocol.RecordString `json:"env"`
	} `json:"interaction"`
}

func (s authState) ended() bool { return !s.Phase.Running() }

func (s authState) signIn() protocol.ChatSignIn {
	in := protocol.ChatSignIn{Provider: s.Provider, Flow: s.Flow, Phase: s.Phase, Message: optional(s.Message)}
	if i := s.Interaction; i != nil {
		in.URL = optional(i.URL)
		switch i.Tag {
		case "terminal":
			in.Command, in.Env = i.Command, i.Env
		case "paste_code":
			in.Paste = protocol.Ptr(protocol.ChatSignInPasteCode)
		case "browser":
			in.Paste = protocol.Ptr(protocol.ChatSignInPasteAddress)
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

// Accounts answers for the providers of one agent's server.
type Accounts struct {
	c     *Client
	agent harness.ID
}

// Accounts answers for the providers of agent's server.
func (c *Client) Accounts(agent harness.ID) Accounts { return Accounts{c: c, agent: agent} }

// Providers are the server's providers; one signed in signs out through the server.
func (a Accounts) Providers(ctx context.Context, refresh bool) ([]protocol.ChatProvider, error) {
	providers, err := a.c.ChatProviders(ctx, a.agent, refresh)
	for i := range providers {
		if providers[i].Status == protocol.ChatProviderStatusReady {
			providers[i].CanSignOut = protocol.Ptr(true)
		}
	}
	return providers, err
}

func (a Accounts) SignIn(ctx context.Context, provider string) (protocol.ChatSignIn, error) {
	return a.c.ChatSignIn(ctx, a.agent, provider)
}

func (a Accounts) SignInAnswer(ctx context.Context, provider, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	return a.c.ChatSignInAnswer(ctx, a.agent, provider, flow, answer)
}

func (a Accounts) SignOut(ctx context.Context, provider string) (*protocol.ChatSignIn, error) {
	return nil, a.c.ChatSignOut(ctx, a.agent, provider)
}

func (a Accounts) Install(ctx context.Context, provider string, cancel bool) (protocol.ChatInstallResult, error) {
	return a.c.ChatInstall(ctx, a.agent, provider, cancel)
}

func (a Accounts) Remove(context.Context, string) error {
	return errors.New("attn removes no program a harness server installed")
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
		providers[i] = p.provider()
	}
	return providers, nil
}

// ChatSignIn starts signing in to provider, or joins the sign-in running for it, and answers the sign-in
// once it shows what the person does or has ended.
func (c *Client) ChatSignIn(ctx context.Context, agent, provider string) (protocol.ChatSignIn, error) {
	l, err := c.accounts(agent)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	p, err := l.connection()
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	_, release, err := p.borrow(ctx, l, true)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	var shown authState
	if err := l.Call(ctx, "auth/start", map[string]any{"provider": provider}, &shown); err != nil {
		release()
		return protocol.ChatSignIn{}, err
	}
	l.keepSignIn(provider, shown, release)
	if shown.Phase != protocol.ChatSignInPhaseStarting {
		return shown.signIn(), nil
	}
	shown, err = l.awaitSignIn(ctx, provider, shown.Flow, func(s authState) bool { return s.Phase != protocol.ChatSignInPhaseStarting })
	return shown.signIn(), err
}

// keepSignIn keeps the server connection that started a running sign-in open until the sign-in ends, since the server
// cancels a sign-in once every connection that started it has closed.
func (l *Link) keepSignIn(provider string, started authState, release func()) {
	if started.ended() {
		release()
		return
	}
	if _, kept := l.b.signIns.LoadOrStore(started.Flow, struct{}{}); kept {
		release()
		return
	}
	end := func() {
		l.b.signIns.Delete(started.Flow)
		release()
	}
	kept := l.c.host.Life().Go("keepSignIn", func() {
		defer end()
		if _, err := l.awaitSignIn(l.c.host.Life().Context(), provider, started.Flow, authState.ended); err != nil {
			l.logf("keeping %s's sign-in %s open: %v", provider, started.Flow, err)
		}
	})
	if !kept {
		end()
	}
}

// ChatSignInAnswer gives the sign-in the person's answer and answers the sign-in once it has ended, or at once with the
// sign-in still waiting and why when the server refuses the answer as not this sign-in's. A pasted answer goes to the
// sign-in as the code its page shows or as the address its browser landed on, by how the sign-in runs.
func (c *Client) ChatSignInAnswer(ctx context.Context, agent, provider, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	l, err := c.accounts(agent)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	var refused *authState
	switch {
	case answer.Cancel:
		refused, err = l.answerSignIn(ctx, "auth/cancel", map[string]any{"provider": provider, "flow": flow})
	case answer.Exited != nil:
		refused, err = l.respondToSignIn(ctx, provider, flow, map[string]any{"_tag": "terminal_exited", "success": *answer.Exited})
	case answer.Pasted != nil:
		refused, err = l.pasteIntoSignIn(ctx, provider, flow, *answer.Pasted)
	}
	switch {
	case err != nil:
		return protocol.ChatSignIn{}, err
	case refused != nil:
		return refused.signIn(), nil
	}
	end, err := l.awaitSignIn(ctx, provider, flow, authState.ended)
	return end.signIn(), err
}

func (l *Link) respondToSignIn(ctx context.Context, provider, flow string, response map[string]any) (*authState, error) {
	return l.answerSignIn(ctx, "auth/respond", map[string]any{"provider": provider, "flow": flow, "response": response})
}

func (l *Link) answerSignIn(ctx context.Context, method string, params map[string]any) (refused *authState, err error) {
	var answer struct {
		Accepted bool   `json:"accepted"`
		Message  string `json:"message"`
	}
	if err := l.Call(ctx, method, params, &answer); err != nil || answer.Accepted {
		return nil, err
	}
	provider, flow := params["provider"].(string), params["flow"].(string)
	state, err := l.awaitSignIn(ctx, provider, flow, func(authState) bool { return true })
	switch {
	case err != nil || state.ended():
		return nil, err
	case answer.Message != "":
		state.Message = answer.Message
		return &state, nil
	}
	return nil, signInGone(provider, flow)
}

func (l *Link) pasteIntoSignIn(ctx context.Context, provider, flow, pasted string) (*authState, error) {
	running, err := l.awaitSignIn(ctx, provider, flow, func(authState) bool { return true })
	if err != nil || running.ended() {
		return nil, err
	}
	switch tag := running.interactionTag(); tag {
	case "paste_code":
		return l.respondToSignIn(ctx, provider, flow, map[string]any{"_tag": "code", "text": pasted})
	case "browser":
		return l.respondToSignIn(ctx, provider, flow, map[string]any{"_tag": "callback", "url": pasted})
	default:
		return nil, fmt.Errorf("%s's sign-in takes no pasted answer while it waits on %q", provider, tag)
	}
}

func (s authState) interactionTag() string {
	if s.Interaction == nil {
		return ""
	}
	return s.Interaction.Tag
}

func signInGone(provider, flow string) error {
	return fmt.Errorf("%s's sign-in %s is no longer running; start a new one", provider, flow)
}

// awaitSignIn watches the provider's sign-in flow until it reaches a state, and fails once another sign-in has taken
// the flow's place.
func (l *Link) awaitSignIn(ctx context.Context, provider, flow string, reached func(authState) bool) (authState, error) {
	var found authState
	var done, gone bool
	err := watchUntil(ctx, l, "auth/watch", func(states []authState, first bool) bool {
		switch state := latest(states, provider); {
		case state != nil && state.Flow == flow:
			found, done = *state, reached(*state)
		case first || state != nil:
			gone = true
		}
		return done || gone
	})
	switch {
	case done:
		return found, nil
	case gone:
		return found, signInGone(provider, flow)
	case err == nil:
		err = fmt.Errorf("the %s server ended its sign-in watch while %s's sign-in ran", l.b.name, provider)
	}
	return found, err
}

func latest[S interface{ provider() string }](states []S, provider string) *S {
	var found *S
	for i := range states {
		if states[i].provider() == provider {
			found = &states[i]
		}
	}
	return found
}

func (s authState) provider() string { return s.Provider }

func watchUntil[S any](ctx context.Context, l *Link, method string, done func(states []S, first bool) bool) error {
	ctx, stop := context.WithCancel(ctx)
	defer stop()
	first, finished := true, false
	err := l.chunks(ctx, method, nil, func(items []json.RawMessage) {
		if finished {
			return
		}
		states := make([]S, 0, len(items))
		for _, item := range items {
			var state S
			if json.Unmarshal(item, &state) == nil {
				states = append(states, state)
			}
		}
		if done(states, first) {
			finished = true
			stop()
		}
		first = false
	})
	if finished {
		return nil
	}
	return err
}

// ChatSignOut signs out of provider; a sign-out the server refuses answers with the server's own words for the person.
func (c *Client) ChatSignOut(ctx context.Context, agent, provider string) error {
	l, err := c.accounts(agent)
	if err != nil {
		return err
	}
	err = l.Call(ctx, "auth/logout", map[string]any{"provider": provider}, nil)
	var refused *effectrpc.Error
	if errors.As(err, &refused) && refused.Message != "" {
		return errors.New(refused.Message)
	}
	return err
}
