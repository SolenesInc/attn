package daemon

import (
	"context"

	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) registerChatAccountParts(parts map[string]machinePart) {
	runs(parts, true, d.listChatProviders)
	runs(parts, false, d.signInToChatProvider)
	runs(parts, false, d.answerChatSignIn)
	runs(parts, false, d.signOutOfChatProvider)
}

func (d *Daemon) listChatProviders(ctx context.Context, msg protocol.ChatProvidersMessage) (protocol.ChatProvidersResult, error) {
	providers, err := d.appServer.ChatProviders(ctx, msg.Agent, protocol.Deref(msg.Refresh))
	return protocol.ChatProvidersResult{Providers: providers}, err
}

func (d *Daemon) signInToChatProvider(ctx context.Context, msg protocol.ChatSignInMessage) (protocol.ChatSignIn, error) {
	return d.appServer.ChatSignIn(ctx, msg.Agent, msg.Provider)
}

func (d *Daemon) answerChatSignIn(ctx context.Context, msg protocol.ChatSignInAnswerMessage) (protocol.ChatSignIn, error) {
	return d.appServer.ChatSignInAnswer(ctx, msg.Agent, msg.Provider, msg.Flow, msg.Exited, protocol.Deref(msg.Cancel))
}

func (d *Daemon) signOutOfChatProvider(ctx context.Context, msg protocol.ChatSignOutMessage) (protocol.ChatProvidersResult, error) {
	if err := d.appServer.ChatSignOut(ctx, msg.Agent, msg.Provider); err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	providers, err := d.appServer.ChatProviders(ctx, msg.Agent, true)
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

func (d *Daemon) handleChatSignIn(client *wsClient, msg protocol.Placed, request string) {
	d.life.Go("handleChatSignIn", func() {
		result := protocol.ChatSignInResultMessage{Event: protocol.EventChatSignInResult, RequestID: request}
		signIn, err := Call[protocol.ChatSignIn](d.life.Context(), d.router(), msg)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.SignIn, result.Success = &signIn, true
		}
		d.sendToClient(client, result)
	})
}
