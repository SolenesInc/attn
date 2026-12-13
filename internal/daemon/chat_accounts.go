package daemon

import (
	"context"
	"fmt"

	"github.com/victorarias/attn/internal/harness"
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

// accounts are the accounts of agent's harness on this machine.
func (d *Daemon) accounts(agent string) (harness.Accounts, error) {
	h, err := d.harness(agent)
	if err != nil {
		return nil, err
	}
	accounts, ok := harness.As[harness.Accounts](h)
	if !ok {
		return nil, fmt.Errorf("%s has no accounts to sign in to", agent)
	}
	return accounts, nil
}

func (d *Daemon) listChatProviders(ctx context.Context, msg protocol.ChatProvidersMessage) (protocol.ChatProvidersResult, error) {
	accounts, err := d.accounts(msg.Agent)
	if err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	providers, err := accounts.Providers(ctx, protocol.Deref(msg.Refresh))
	return protocol.ChatProvidersResult{Providers: providers}, err
}

func (d *Daemon) signInToChatProvider(ctx context.Context, msg protocol.ChatSignInMessage) (protocol.ChatSignIn, error) {
	accounts, err := d.accounts(msg.Agent)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	return accounts.SignIn(ctx, msg.Provider)
}

func (d *Daemon) answerChatSignIn(ctx context.Context, msg protocol.ChatSignInAnswerMessage) (protocol.ChatSignIn, error) {
	accounts, err := d.accounts(msg.Agent)
	if err != nil {
		return protocol.ChatSignIn{}, err
	}
	return accounts.SignInAnswer(ctx, msg.Provider, msg.Flow, harness.SignInAnswer{Exited: msg.Exited, Cancel: protocol.Deref(msg.Cancel)})
}

func (d *Daemon) installChatProvider(ctx context.Context, msg protocol.ChatInstallMessage) (protocol.ChatInstallResult, error) {
	accounts, err := d.accounts(msg.Agent)
	if err != nil {
		return protocol.ChatInstallResult{}, err
	}
	result, err := accounts.Install(ctx, msg.Provider, protocol.Deref(msg.Cancel))
	if err == nil && result.Install.Phase == protocol.ChatInstallPhaseSucceeded {
		d.projectHarnessCatalog()
	}
	return result, err
}

func (d *Daemon) signOutOfChatProvider(ctx context.Context, msg protocol.ChatSignOutMessage) (protocol.ChatProvidersResult, error) {
	accounts, err := d.accounts(msg.Agent)
	if err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	signOut, err := accounts.SignOut(ctx, msg.Provider)
	if err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	providers, err := accounts.Providers(ctx, signOut == nil)
	return protocol.ChatProvidersResult{Providers: providers, SignOut: signOut}, err
}

func (d *Daemon) removeChatProvider(ctx context.Context, msg protocol.ChatRemoveMessage) (protocol.ChatProvidersResult, error) {
	accounts, err := d.accounts(msg.Agent)
	if err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	if err := accounts.Remove(ctx, msg.Provider); err != nil {
		return protocol.ChatProvidersResult{}, err
	}
	d.projectHarnessCatalog()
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
			result.Providers, result.SignOut, result.Success = d.withLogos(agent, answer.Providers), answer.SignOut, true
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
