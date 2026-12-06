package daemon

import (
	"cmp"
	"context"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
)

// chatAnswer is the owner's answer to a call on a chat's server.
type chatAnswer struct {
	Accepted *bool                    `json:"accepted,omitempty"`
	Model    string                   `json:"model,omitempty"`
	Moved    []protocol.ChatMovedCall `json:"moved,omitempty"`
	Held     []protocol.ChatHeldCall  `json:"held,omitempty"`
}

func (d *Daemon) registerChatParts(parts map[string]machinePart) {
	runs(parts, false, d.stopChat)
	runs(parts, false, d.continueChat)
	runs(parts, false, d.approveChat)
	runs(parts, false, d.backgroundChat)
	runs(parts, false, d.stopChatJob)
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
		d.rememberChatModel(msg, answer)
		return answer, nil
	})
}

func (d *Daemon) rememberChatModel(msg *protocol.ChatModelMessage, chosen chatAnswer) {
	model := cmp.Or(msg.Model, chosen.Model)
	session := d.store.Get(protocol.TrimID(msg.SessionID))
	if model == "" || session == nil {
		return
	}
	agent := string(session.Agent)
	for key, value := range map[string]string{setting.ChatModel.For(agent).Key: model, setting.ChatEffort.For(agent).Key: protocol.Deref(msg.Effort)} {
		if _, err := d.setSetting(d.life.Context(), &protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: value}); err != nil {
			d.logf("chat_model: remember %s for new %s chats: %v", key, agent, err)
		}
	}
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
		result.Success, result.Accepted = err == nil, answer.Accepted
		result.Moved, result.Held = answer.Moved, answer.Held
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) stopChat(ctx context.Context, msg protocol.ChatStopMessage) (chatAnswer, error) {
	return chatAnswer{}, d.appServer.ChatStop(ctx, msg.SessionID, msg.RequestID)
}

func (d *Daemon) continueChat(ctx context.Context, msg protocol.ChatContinueMessage) (chatAnswer, error) {
	return chatAnswer{}, d.appServer.ChatContinue(ctx, msg.SessionID)
}

func (d *Daemon) approveChat(ctx context.Context, msg protocol.ChatApproveMessage) (chatAnswer, error) {
	accepted, err := d.appServer.ChatApprove(ctx, msg.SessionID, msg.Approval, msg.Allow)
	return chatAnswer{Accepted: &accepted}, err
}

func (d *Daemon) backgroundChat(ctx context.Context, msg protocol.ChatBackgroundMessage) (chatAnswer, error) {
	moved, held, err := d.appServer.ChatBackground(ctx, msg.SessionID)
	return chatAnswer{Moved: moved, Held: held}, err
}

func (d *Daemon) stopChatJob(ctx context.Context, msg protocol.ChatJobStopMessage) (chatAnswer, error) {
	return chatAnswer{}, d.appServer.ChatJobStop(ctx, msg.SessionID, protocol.Deref(msg.Job), msg.RequestID)
}

func (d *Daemon) chooseChatModel(ctx context.Context, msg protocol.ChatModelMessage) (chatAnswer, error) {
	model, err := d.appServer.ChatModel(ctx, msg.SessionID, msg.Model, protocol.Deref(msg.Effort))
	return chatAnswer{Model: model}, err
}

// chatLaunchModel is the model and effort a chat the user starts runs on: the model the launch named, else the last
// choice in a chat of its harness, else the harness's default model.
func (d *Daemon) chatLaunchModel(agent, model, effort string) (string, string) {
	if model == "" {
		if last := strings.TrimSpace(d.setting(setting.ChatModel.For(agent))); last != "" {
			return last, cmp.Or(effort, strings.TrimSpace(d.setting(setting.ChatEffort.For(agent))))
		}
	}
	return d.resolveLaunchModel(agent, model), d.resolveLaunchEffort(agent, effort)
}
