package daemon

import (
	"context"
	"errors"
	"sync"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/appserver"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) registerChatAccountParts(parts map[string]machinePart) {
	runs(parts, true, d.listChatProviders)
	runs(parts, false, d.signInToChatProvider)
	runs(parts, false, d.answerChatSignIn)
	runs(parts, false, d.signOutOfChatProvider)
	runs(parts, false, d.installChatProvider)
}

// accounts are the accounts of agent on this machine: its harness's own, else those of its app server.
func (d *Daemon) accounts(agent string) harness.Accounts {
	if h, err := d.harness(agent); err == nil {
		if accounts, ok := harness.As[harness.Accounts](h); ok {
			return accounts
		}
	}
	return serverAccounts{servers: d.appServer, agent: agent}
}

type serverAccounts struct {
	servers *appserver.Client
	agent   string
}

func (s serverAccounts) Providers(ctx context.Context, refresh bool) ([]protocol.ChatProvider, error) {
	return s.servers.ChatProviders(ctx, s.agent, refresh)
}

func (s serverAccounts) SignIn(ctx context.Context, provider string) (protocol.ChatSignIn, error) {
	return s.servers.ChatSignIn(ctx, s.agent, provider)
}

func (s serverAccounts) SignInAnswer(ctx context.Context, provider, flow string, answer harness.SignInAnswer) (protocol.ChatSignIn, error) {
	return s.servers.ChatSignInAnswer(ctx, s.agent, provider, flow, answer)
}

func (s serverAccounts) SignOut(ctx context.Context, provider string) error {
	return s.servers.ChatSignOut(ctx, s.agent, provider)
}

func (s serverAccounts) Install(ctx context.Context, provider string, cancel bool) (protocol.ChatInstallResult, error) {
	return s.servers.ChatInstall(ctx, s.agent, provider, cancel)
}

func (d *Daemon) listChatProviders(ctx context.Context, msg protocol.ChatProvidersMessage) (protocol.ChatProvidersResult, error) {
	providers, err := d.accounts(msg.Agent).Providers(ctx, protocol.Deref(msg.Refresh))
	return protocol.ChatProvidersResult{Providers: providers}, err
}

func (d *Daemon) signInToChatProvider(ctx context.Context, msg protocol.ChatSignInMessage) (protocol.ChatSignIn, error) {
	return d.accounts(msg.Agent).SignIn(ctx, msg.Provider)
}

func (d *Daemon) answerChatSignIn(ctx context.Context, msg protocol.ChatSignInAnswerMessage) (protocol.ChatSignIn, error) {
	return d.accounts(msg.Agent).SignInAnswer(ctx, msg.Provider, msg.Flow, harness.SignInAnswer{Exited: msg.Exited, Pasted: msg.Pasted, Cancel: protocol.Deref(msg.Cancel)})
}

func (d *Daemon) installChatProvider(ctx context.Context, msg protocol.ChatInstallMessage) (protocol.ChatInstallResult, error) {
	return d.accounts(msg.Agent).Install(ctx, msg.Provider, protocol.Deref(msg.Cancel))
}

func (d *Daemon) signOutOfChatProvider(ctx context.Context, msg protocol.ChatSignOutMessage) (protocol.ChatProvidersResult, error) {
	accounts := d.accounts(msg.Agent)
	if err := accounts.SignOut(ctx, msg.Provider); err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	providers, err := accounts.Providers(ctx, true)
	return protocol.ChatProvidersResult{Providers: providers}, err
}

func (d *Daemon) handleChatProviders(client *wsClient, msg protocol.Placed, request, host, agent string) {
	d.life.Go("handleChatProviders", func() {
		result := protocol.ChatProvidersResultMessage{Event: protocol.EventChatProvidersResult, RequestID: request, Host: host, Agent: agent}
		answer, err := Call[protocol.ChatProvidersResult](d.life.Context(), d.router(), msg)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.Providers, result.Success = d.withLogos(agent, answer.Providers), true
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) withLogos(agent string, providers []protocol.ChatProvider) []protocol.ChatProvider {
	h, err := d.harness(agent)
	if err != nil {
		return providers
	}
	logos := h.Facts().ProviderLogos
	for i := range providers {
		if hash := logos[providers[i].ID].Hash(); hash != "" {
			providers[i].Logo = protocol.Ptr(hash)
		}
	}
	return providers
}

func (d *Daemon) handleChatSignIn(client *wsClient, msg protocol.Placed, request string, flow signInFlow) {
	flow.host = d.machineFor(flow.host).Outpost()
	d.signIns.mu.Lock()
	generation := client.signIns.generation
	d.signIns.mu.Unlock()
	d.life.Go("handleChatSignIn", func() {
		result := protocol.ChatSignInResultMessage{Event: protocol.EventChatSignInResult, RequestID: request}
		ctx := d.life.Context()
		starting := msg.CommandName() == protocol.CmdChatSignIn
		var signIn protocol.ChatSignIn
		var err error
		if starting {
			unlock := d.signIns.lockProvider(flow.signInProvider)
			defer unlock()
			err = d.flushSignInCancellations(ctx, flow.signInProvider)
			if err == nil {
				signIn, err = Call[protocol.ChatSignIn](ctx, d.router(), msg)
			}
		} else {
			signIn, err = Call[protocol.ChatSignIn](ctx, d.router(), msg)
		}
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.SignIn, result.Success = &signIn, true
			flow.flow = signIn.Flow
			switch {
			case !signIn.Phase.Running():
				d.endHeldSignIn(flow)
			case starting:
				d.holdSignIn(client, flow, generation)
			}
		}
		d.sendToClient(client, result)
	})
}

type signInProvider struct{ host, agent, provider string }

type signInFlow struct {
	signInProvider
	flow string
}

type heldSignIns struct {
	flows      map[signInFlow]struct{}
	generation uint64
	closed     bool
}

type chatSignIns struct {
	mu      sync.Mutex
	gates   map[signInProvider]*signInProviderGate
	pending map[signInFlow]struct{}
}

type signInProviderGate struct {
	mu    sync.Mutex
	users int
}

func (s *chatSignIns) lockProvider(provider signInProvider) func() {
	s.mu.Lock()
	if s.gates == nil {
		s.gates = make(map[signInProvider]*signInProviderGate)
	}
	gate := s.gates[provider]
	if gate == nil {
		gate = &signInProviderGate{}
		s.gates[provider] = gate
	}
	gate.users++
	s.mu.Unlock()
	gate.mu.Lock()
	return func() {
		gate.mu.Unlock()
		s.mu.Lock()
		gate.users--
		if gate.users == 0 {
			delete(s.gates, provider)
		}
		s.mu.Unlock()
	}
}

func (d *Daemon) holdSignIn(client *wsClient, flow signInFlow, generation uint64) {
	d.signIns.mu.Lock()
	defer d.signIns.mu.Unlock()
	if client.signIns.closed || client.signIns.generation != generation {
		d.abandonSignInLocked(flow)
		return
	}
	if client.signIns.flows == nil {
		client.signIns.flows = make(map[signInFlow]struct{})
	}
	client.signIns.flows[flow] = struct{}{}
	delete(d.signIns.pending, flow)
}

func (d *Daemon) endHeldSignIn(flow signInFlow) {
	d.signIns.mu.Lock()
	defer d.signIns.mu.Unlock()
	d.wsHub.mu.RLock()
	defer d.wsHub.mu.RUnlock()
	for client := range d.wsHub.connections {
		delete(client.signIns.flows, flow)
	}
}

func (d *Daemon) leaveSignIns(client *wsClient, closing bool) {
	d.signIns.mu.Lock()
	defer d.signIns.mu.Unlock()
	left := client.signIns.flows
	client.signIns.flows = nil
	client.signIns.generation++
	client.signIns.closed = client.signIns.closed || closing
	for flow := range left {
		d.abandonSignInLocked(flow)
	}
}

func (d *Daemon) abandonSignInLocked(flow signInFlow) {
	d.wsHub.mu.RLock()
	for other := range d.wsHub.connections {
		if _, held := other.signIns.flows[flow]; held {
			d.wsHub.mu.RUnlock()
			return
		}
	}
	d.wsHub.mu.RUnlock()
	if _, pending := d.signIns.pending[flow]; pending {
		return
	}
	if d.signIns.pending == nil {
		d.signIns.pending = make(map[signInFlow]struct{})
	}
	d.signIns.pending[flow] = struct{}{}
	d.scheduleSignInCancellation(flow.signInProvider)
}

func (d *Daemon) retryOutpostSignInCancellations(host string) {
	d.signIns.mu.Lock()
	defer d.signIns.mu.Unlock()
	for flow := range d.signIns.pending {
		if flow.host == host {
			d.scheduleSignInCancellation(flow.signInProvider)
		}
	}
}

func (d *Daemon) scheduleSignInCancellation(provider signInProvider) {
	d.life.Go("cancelSignIn", func() {
		unlock := d.signIns.lockProvider(provider)
		defer unlock()
		_ = d.flushSignInCancellations(d.life.Context(), provider)
	})
}

func (d *Daemon) flushSignInCancellations(ctx context.Context, provider signInProvider) error {
	d.signIns.mu.Lock()
	var pending []signInFlow
	for flow := range d.signIns.pending {
		if flow.signInProvider == provider {
			pending = append(pending, flow)
		}
	}
	d.signIns.mu.Unlock()
	for _, flow := range pending {
		cancel := protocol.ChatSignInAnswerMessage{Cmd: protocol.CmdChatSignInAnswer, RequestID: flow.flow, Host: flow.host, Agent: flow.agent, Provider: flow.provider, Flow: flow.flow, Cancel: protocol.Ptr(true)}
		conn, err := d.router().bridge(cancel)
		var unreachable *outpostUnreachableError
		if errors.As(err, &unreachable) {
			return err
		}
		if err == nil && conn != nil {
			err = conn.Call(ctx, bridgeCall, cancel, nil)
			var rejected *bridge.CallRejected
			if err != nil && (conn.Context().Err() != nil || !errors.As(err, &rejected)) {
				return err
			}
		} else if err == nil {
			_, err = d.answerChatSignIn(ctx, cancel)
		}
		if err != nil {
			d.logf("cancelling %s's sign-in %s, which its client left: %v", flow.provider, flow.flow, err)
		}
		d.signIns.mu.Lock()
		delete(d.signIns.pending, flow)
		d.signIns.mu.Unlock()
	}
	return nil
}

func (d *Daemon) handleChatInstall(client *wsClient, msg protocol.ChatInstallMessage) {
	d.life.Go("handleChatInstall", func() {
		result := protocol.ChatInstallResultMessage{Event: protocol.EventChatInstallResult, RequestID: msg.RequestID, Host: msg.Host, Agent: msg.Agent}
		answer, err := Call[protocol.ChatInstallResult](d.life.Context(), d.router(), msg)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			provider := d.withLogos(msg.Agent, []protocol.ChatProvider{answer.Provider})[0]
			result.Install, result.Provider, result.Success = &answer.Install, &provider, true
		}
		d.sendToClient(client, result)
	})
}
