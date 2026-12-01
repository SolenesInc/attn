package daemon

import (
	"context"
	"maps"
	"slices"
	"sync"

	"github.com/victorarias/attn/internal/harness/appserver"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) registerChatAccountParts(parts map[string]machinePart) {
	runs(parts, true, d.listChatProviders)
	runs(parts, false, d.signInToChatProvider)
	runs(parts, false, d.answerChatSignIn)
	runs(parts, false, d.signOutOfChatProvider)
	runs(parts, false, d.installChatProvider)
	runs(parts, false, d.removeChatProvider)
}

func (d *Daemon) listChatProviders(ctx context.Context, msg protocol.ChatProvidersMessage) (protocol.ChatProvidersResult, error) {
	providers, err := d.appServer.ChatProviders(ctx, msg.Agent, protocol.Deref(msg.Refresh))
	return protocol.ChatProvidersResult{Providers: providers}, err
}

func (d *Daemon) signInToChatProvider(ctx context.Context, msg protocol.ChatSignInMessage) (protocol.ChatSignIn, error) {
	return d.appServer.ChatSignIn(ctx, msg.Agent, msg.Provider)
}

func (d *Daemon) answerChatSignIn(ctx context.Context, msg protocol.ChatSignInAnswerMessage) (protocol.ChatSignIn, error) {
	return d.appServer.ChatSignInAnswer(ctx, msg.Agent, msg.Provider, msg.Flow, appserver.SignInAnswer{Exited: msg.Exited, Pasted: msg.Pasted, Cancel: protocol.Deref(msg.Cancel)})
}

func (d *Daemon) installChatProvider(ctx context.Context, msg protocol.ChatInstallMessage) (protocol.ChatInstallResult, error) {
	return d.appServer.ChatInstall(ctx, msg.Agent, msg.Provider, protocol.Deref(msg.Cancel))
}

func (d *Daemon) signOutOfChatProvider(ctx context.Context, msg protocol.ChatSignOutMessage) (protocol.ChatProvidersResult, error) {
	return d.providersAfter(ctx, msg.Agent, d.appServer.ChatSignOut(ctx, msg.Agent, msg.Provider))
}

func (d *Daemon) removeChatProvider(ctx context.Context, msg protocol.ChatRemoveMessage) (protocol.ChatProvidersResult, error) {
	return d.providersAfter(ctx, msg.Agent, d.appServer.ChatRemove(ctx, msg.Agent, msg.Provider))
}

func (d *Daemon) providersAfter(ctx context.Context, agent string, err error) (protocol.ChatProvidersResult, error) {
	if err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	providers, err := d.appServer.ChatProviders(ctx, agent, true)
	return protocol.ChatProvidersResult{Providers: providers}, err
}

func (d *Daemon) handleChatProviders(client *wsClient, msg protocol.Placed, request, host, agent string) {
	d.life.Go("handleChatProviders", func() {
		result := protocol.ChatProvidersResultMessage{Event: protocol.EventChatProvidersResult, RequestID: request, Host: host, Agent: agent}
		answer, err := Call[protocol.ChatProvidersResult](d.life.Context(), d.router(), msg)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.Providers, result.Success = answer.Providers, true
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleChatSignIn(client *wsClient, msg protocol.Placed, request string, flow signInFlow) {
	d.life.Go("handleChatSignIn", func() {
		result := protocol.ChatSignInResultMessage{Event: protocol.EventChatSignInResult, RequestID: request}
		signIn, err := Call[protocol.ChatSignIn](d.life.Context(), d.router(), msg)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.SignIn, result.Success = &signIn, true
			flow.flow = signIn.Flow
			d.holdSignIn(client, flow, signIn.Phase)
		}
		d.sendToClient(client, result)
	})
}

// signInFlow names one sign-in of a provider of an agent's server on a machine.
type signInFlow struct{ host, agent, provider, flow string }

// heldSignIns are the running sign-ins a client started or joined, which end when the client leaves them.
type heldSignIns struct {
	mu     sync.Mutex
	flows  map[signInFlow]struct{}
	closed bool
}

func (h *heldSignIns) hold(flow signInFlow) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.closed {
		return false
	}
	if h.flows == nil {
		h.flows = make(map[signInFlow]struct{})
	}
	h.flows[flow] = struct{}{}
	return true
}

func (h *heldSignIns) holds(flow signInFlow) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	_, held := h.flows[flow]
	return held
}

func (h *heldSignIns) ended(flow signInFlow) {
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.flows, flow)
}

func (h *heldSignIns) release(closing bool) []signInFlow {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.closed = h.closed || closing
	flows := slices.Collect(maps.Keys(h.flows))
	h.flows = nil
	return flows
}

func (d *Daemon) holdSignIn(client *wsClient, flow signInFlow, phase protocol.ChatSignInPhase) {
	switch {
	case !phase.Running():
		client.signIns.ended(flow)
	case !client.signIns.hold(flow):
		d.cancelSignIns([]signInFlow{flow})
	}
}

// leaveSignIns lets go of the sign-ins client holds and cancels each that no other client holds.
func (d *Daemon) leaveSignIns(client *wsClient, closing bool) {
	left := client.signIns.release(closing)
	d.wsHub.mu.RLock()
	left = slices.DeleteFunc(left, func(flow signInFlow) bool {
		for other := range d.wsHub.connections {
			if other != client && other.signIns.holds(flow) {
				return true
			}
		}
		return false
	})
	d.wsHub.mu.RUnlock()
	d.cancelSignIns(left)
}

func (d *Daemon) cancelSignIns(flows []signInFlow) {
	for _, flow := range flows {
		d.life.Go("cancelSignIn", func() {
			cancel := protocol.ChatSignInAnswerMessage{Cmd: protocol.CmdChatSignInAnswer, RequestID: flow.flow, Host: flow.host, Agent: flow.agent, Provider: flow.provider, Flow: flow.flow, Cancel: protocol.Ptr(true)}
			if _, err := Call[protocol.ChatSignIn](d.life.Context(), d.router(), cancel); err != nil {
				d.logf("cancelling %s's sign-in %s, which its client left: %v", flow.provider, flow.flow, err)
			}
		})
	}
}

func (d *Daemon) handleChatInstall(client *wsClient, msg protocol.ChatInstallMessage) {
	d.life.Go("handleChatInstall", func() {
		result := protocol.ChatInstallResultMessage{Event: protocol.EventChatInstallResult, RequestID: msg.RequestID, Host: msg.Host, Agent: msg.Agent}
		answer, err := Call[protocol.ChatInstallResult](d.life.Context(), d.router(), msg)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.Install, result.Provider, result.Success = &answer.Install, &answer.Provider, true
		}
		d.sendToClient(client, result)
	})
}
