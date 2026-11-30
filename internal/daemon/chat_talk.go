package daemon

import (
	"cmp"
	"context"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
)

// chatAnswer is the owner's answer to a call on a chat's server.
type chatAnswer struct {
	Accepted  *bool    `json:"accepted,omitempty"`
	Model     string   `json:"model,omitempty"`
	Provider  string   `json:"provider,omitempty"`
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
		d.rememberChatModel(msg, answer)
		return answer, nil
	})
}

func (d *Daemon) rememberChatModel(msg *protocol.ChatModelMessage, chosen chatAnswer) {
	provider, model := cmp.Or(protocol.Deref(msg.Provider), chosen.Provider), cmp.Or(msg.Model, chosen.Model)
	session := d.store.Get(protocol.TrimID(msg.SessionID))
	if provider == "" || model == "" || session == nil {
		return
	}
	agent := string(session.Agent)
	for key, value := range map[string]string{chatModelSetting(agent, provider).Key: model, chatEffortSetting(agent, provider).Key: protocol.Deref(msg.Effort)} {
		if _, err := d.setSetting(&protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: value}); err != nil {
			d.logf("chat_model: remember %s for new %s chats on %s: %v", key, agent, provider, err)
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
		result.Success, result.Accepted, result.Withdrawn = err == nil, answer.Accepted, answer.Withdrawn
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) stopChat(ctx context.Context, msg protocol.ChatStopMessage) (chatAnswer, error) {
	withdrawn, err := d.appServer.ChatStop(ctx, msg.SessionID, msg.RequestID)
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
	model, provider, err := d.appServer.ChatModel(ctx, msg.SessionID, msg.Model, protocol.Deref(msg.Effort))
	return chatAnswer{Model: model, Provider: provider}, err
}

// chatLaunchModel is the model and effort a chat the user starts runs on: the model the launch named, or with none
// named, the last choice in a chat on the provider of the harness's default model, then that default.
func (d *Daemon) chatLaunchModel(ctx context.Context, host, agent, model, effort string) (string, string) {
	fallback := d.defaultLaunchModel(agent)
	if model != "" || fallback == "" {
		return d.resolveLaunchModel(agent, model), d.resolveLaunchEffort(agent, effort)
	}
	if entry, listed := d.machineModel(ctx, host, agent, fallback); listed {
		if last := strings.TrimSpace(d.setting(chatModelSetting(agent, entry.Provider))); last != "" {
			if effort == "" {
				effort = strings.TrimSpace(d.setting(chatEffortSetting(agent, entry.Provider)))
			}
			return last, effort
		}
	}
	return fallback, d.resolveLaunchEffort(agent, effort)
}

func (d *Daemon) machineModel(ctx context.Context, host, agent, id string) (protocol.HarnessModel, bool) {
	catalog, err := Call[protocol.AgentCatalogResult](ctx, d.router(), protocol.AgentCatalogMessage{Cmd: protocol.CmdAgentCatalog, Host: host, ModelsFor: &agent})
	if err != nil {
		d.logf("chat launch: the models of %s on %q: %v", agent, host, err)
		return protocol.HarnessModel{}, false
	}
	i := slices.IndexFunc(catalog.Models, func(m protocol.HarnessModel) bool { return m.ID == id })
	if i < 0 {
		return protocol.HarnessModel{}, false
	}
	return catalog.Models[i], true
}

func chatModelSetting(agent, provider string) *setting.Setting {
	return setting.ChatModel.For(agent).For(provider)
}

func chatEffortSetting(agent, provider string) *setting.Setting {
	return setting.ChatEffort.For(agent).For(provider)
}
