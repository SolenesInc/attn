package daemon

import (
	"context"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
)

// chatAnswer is the owner's answer to a call on a chat's server.
type chatAnswer struct {
	Accepted  *bool    `json:"accepted,omitempty"`
	Withdrawn []string `json:"withdrawn,omitempty"`
}

func (d *Daemon) registerChatParts(parts map[string]machinePart) {
	runs(parts, false, d.stopChat)
	runs(parts, false, d.continueChat)
	runs(parts, false, d.approveChat)
	runs(parts, false, d.chooseChatModel)
}

func (d *Daemon) handleChatSend(client *wsClient, msg *protocol.ChatSendMessage) {
	d.inChatProfile(client, msg.SessionID, msg.RequestID, func(ctx context.Context) (chatAnswer, error) {
		attempt := d.placeDelivery(ctx, msg.SessionID, sessionmonitor.ComposedInput(msg.RequestID, msg.Text))
		if attempt.Stage != sessionmonitor.Placed {
			return chatAnswer{}, attempt.Err
		}
		return chatAnswer{}, nil
	})
}

// answerChat sends msg to the chat's owner and answers the client with what its server said.
func (d *Daemon) answerChat(client *wsClient, session protocol.SessionID, request string, msg protocol.Placed) {
	d.inChatProfile(client, session, request, func(ctx context.Context) (chatAnswer, error) {
		return Call[chatAnswer](ctx, d.router(), msg)
	})
}

func (d *Daemon) handleChatModel(client *wsClient, msg *protocol.ChatModelMessage) {
	d.inChatProfile(client, msg.SessionID, msg.RequestID, func(ctx context.Context) (chatAnswer, error) {
		answer, err := Call[chatAnswer](ctx, d.router(), *msg)
		if err != nil {
			return answer, err
		}
		provider := providerOf(msg.Model)
		for key, value := range map[string]string{setting.ChatModel.For(provider).Key: msg.Model, setting.ChatEffort.For(provider).Key: protocol.Deref(msg.Effort)} {
			if _, err := d.setSetting(&protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: value}); err != nil {
				d.logf("chat_model: remember %s for new %s chats: %v", key, provider, err)
			}
		}
		return answer, nil
	})
}

func (d *Daemon) inChatProfile(client *wsClient, session protocol.SessionID, request string, call func(context.Context) (chatAnswer, error)) {
	result := protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: request}
	profile, err := d.chatProfile(client, session)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
		return
	}
	d.life.Go("answerChat", func() {
		answer, err := call(d.life.Context())
		if client.selectedProfile() != profile {
			return
		}
		result.Success, result.Accepted, result.Withdrawn = err == nil, answer.Accepted, answer.Withdrawn
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) stopChat(ctx context.Context, msg protocol.ChatStopMessage) (chatAnswer, error) {
	withdrawn, err := d.appServer.ChatStop(ctx, msg.SessionID)
	return chatAnswer{Withdrawn: withdrawn}, err
}

func (d *Daemon) continueChat(ctx context.Context, msg protocol.ChatContinueMessage) (chatAnswer, error) {
	return chatAnswer{}, d.appServer.ChatContinue(ctx, msg.SessionID)
}

func (d *Daemon) approveChat(ctx context.Context, msg protocol.ChatApproveMessage) (chatAnswer, error) {
	accepted, err := d.appServer.ChatApprove(ctx, msg.SessionID, msg.Approval, msg.Allow)
	return chatAnswer{Accepted: &accepted}, err
}

func (d *Daemon) chooseChatModel(ctx context.Context, msg protocol.ChatModelMessage) (chatAnswer, error) {
	return chatAnswer{}, d.appServer.ChatModel(ctx, msg.SessionID, msg.Model, protocol.Deref(msg.Effort))
}

// chatLaunchModel is the model and effort a chat the user starts runs on: the model the launch named, or for a launch
// that names a provider alone, as provider/, or nothing, that provider's last choice in a chat, then the harness's
// default when it names the provider. With nothing named, the provider is the default's.
func (d *Daemon) chatLaunchModel(agent, model, effort string) (string, string) {
	provider, named, qualified := strings.Cut(model, "/")
	if named != "" || (!qualified && model != "") {
		return model, d.resolveLaunchEffort(agent, effort)
	}
	if !qualified {
		provider = providerOf(d.defaultLaunchModel(agent))
	}
	if provider == "" {
		return "", d.resolveLaunchEffort(agent, effort)
	}
	if last := strings.TrimSpace(d.setting(setting.ChatModel.For(provider))); last != "" {
		if effort == "" {
			effort = strings.TrimSpace(d.setting(setting.ChatEffort.For(provider)))
		}
		return last, effort
	}
	if fallback := d.defaultLaunchModel(agent); providerOf(fallback) == provider {
		return fallback, d.resolveLaunchEffort(agent, effort)
	}
	return provider + "/", effort
}

func providerOf(model string) string {
	provider, _, _ := strings.Cut(strings.TrimSpace(model), "/")
	return provider
}
