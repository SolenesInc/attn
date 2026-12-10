package testworld

import (
	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
)

// ChatProviders lists the providers of agent's server on host, reread, and fails the test when the daemon refuses.
func ChatProviders(app *Peer, host, agent string) map[string]protocol.ChatProvider {
	app.T.Helper()
	request := uuid.NewString()
	return chatProvidersAnswer(app, protocol.ChatProvidersMessage{Cmd: protocol.CmdChatProviders, RequestID: request, Host: host, Agent: agent, Refresh: protocol.Ptr(true)}, request)
}

// ChatSignOut signs out of provider and answers the providers as they are after it.
func ChatSignOut(app *Peer, host, agent, provider string) map[string]protocol.ChatProvider {
	app.T.Helper()
	request := uuid.NewString()
	return chatProvidersAnswer(app, protocol.ChatSignOutMessage{Cmd: protocol.CmdChatSignOut, RequestID: request, Host: host, Agent: agent, Provider: provider}, request)
}

// StartChatSignOut sends chat_sign_out and answers the daemon's reply as it came, with the sign-out the person runs
// in a terminal when there is one.
func StartChatSignOut(app *Peer, host, agent, provider string) protocol.ChatProvidersResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return providersReply(app, protocol.ChatSignOutMessage{Cmd: protocol.CmdChatSignOut, RequestID: request, Host: host, Agent: agent, Provider: provider}, request)
}

// ChatRemove sends chat_remove and answers the daemon's reply as it came.
func ChatRemove(app *Peer, host, agent, provider string) protocol.ChatProvidersResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return providersReply(app, protocol.ChatRemoveMessage{Cmd: protocol.CmdChatRemove, RequestID: request, Host: host, Agent: agent, Provider: provider}, request)
}

func providersReply(app *Peer, msg any, request string) protocol.ChatProvidersResultMessage {
	app.T.Helper()
	return Request(app, msg, protocol.EventChatProvidersResult, func(r protocol.ChatProvidersResultMessage) bool { return r.RequestID == request })
}

func chatProvidersAnswer(app *Peer, msg any, request string) map[string]protocol.ChatProvider {
	app.T.Helper()
	answer := providersReply(app, msg, request)
	if !answer.Success {
		app.T.Fatalf("listing providers: %s", protocol.Deref(answer.Error))
	}
	providers := map[string]protocol.ChatProvider{}
	for _, p := range answer.Providers {
		providers[p.ID] = p
	}
	return providers
}

// StartChatSignIn starts signing in to provider and answers the daemon's reply as it came.
func StartChatSignIn(app *Peer, host, agent, provider string) protocol.ChatSignInResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return Request(app, protocol.ChatSignInMessage{Cmd: protocol.CmdChatSignIn, RequestID: request, Host: host, Agent: agent, Provider: provider},
		protocol.EventChatSignInResult, func(r protocol.ChatSignInResultMessage) bool { return r.RequestID == request })
}

// AnswerChatSignIn sends chat_sign_in_answer for the sign-in and answers the daemon's reply as it came.
func AnswerChatSignIn(app *Peer, answer protocol.ChatSignInAnswerMessage) protocol.ChatSignInResultMessage {
	app.T.Helper()
	answer.Cmd, answer.RequestID = protocol.CmdChatSignInAnswer, uuid.NewString()
	return Request(app, answer, protocol.EventChatSignInResult, func(r protocol.ChatSignInResultMessage) bool { return r.RequestID == answer.RequestID })
}

// SendChatInstall sends chat_install without waiting for its answer, which comes only once the install ends, and
// returns its request id for AwaitChatInstall.
func SendChatInstall(app *Peer, host, agent, provider string, cancel bool) string {
	app.T.Helper()
	request := uuid.NewString()
	app.Send(protocol.ChatInstallMessage{Cmd: protocol.CmdChatInstall, RequestID: request, Host: host, Agent: agent, Provider: provider, Cancel: &cancel})
	return request
}

// AwaitChatInstall waits for the answer to the chat_install sent as request.
func AwaitChatInstall(app *Peer, request string) protocol.ChatInstallResultMessage {
	app.T.Helper()
	return Await(app, protocol.EventChatInstallResult, func(r protocol.ChatInstallResultMessage) bool { return r.RequestID == request })
}
