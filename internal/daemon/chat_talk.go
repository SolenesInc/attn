package daemon

import (
	"context"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
)

// chatAnswer is the owner's answer to a call on a chat.
type chatAnswer struct{}

func (d *Daemon) registerChatParts(parts map[string]machinePart) {
	runs(parts, false, d.stopChat)
	runs(parts, false, d.continueChat)
	runs(parts, false, d.chooseChatModel)
	runs(parts, false, d.saveSessionAgent)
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

func (d *Daemon) inChatProfile(client *wsClient, session protocol.SessionID, request string, call func(context.Context) (chatAnswer, error)) {
	result := protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: request}
	profile, err := d.chatProfile(client, session)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
		return
	}
	d.life.Go("answerChat", func() {
		_, err := call(d.life.Context())
		if client.selectedProfile() != profile {
			return
		}
		result.Success = err == nil
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) stopChat(ctx context.Context, msg protocol.ChatStopMessage) (chatAnswer, error) {
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	return chatAnswer{}, chat.Interrupt(ctx, msg.SessionID, msg.RequestID)
}

func (d *Daemon) continueChat(ctx context.Context, msg protocol.ChatContinueMessage) (chatAnswer, error) {
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	return chatAnswer{}, chat.Continue(ctx, msg.SessionID)
}

func (d *Daemon) chooseChatModel(ctx context.Context, msg protocol.ChatModelMessage) (chatAnswer, error) {
	end, ok := d.beginChatSwitch(ctx, msg.SessionID)
	if !ok {
		return chatAnswer{}, ctx.Err()
	}
	defer end()
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	if to := protocol.Deref(msg.Harness); to != "" && to != d.agentOf(msg.SessionID) {
		if _, err := d.adapter(to, harness.Chat); err != nil {
			return chatAnswer{}, protocol.Refuse(protocol.RefusalInvalidInput, "a chat cannot switch to %s: %v", to, err)
		}
		return chatAnswer{}, chat.Leave(ctx, msg.SessionID, harness.Choice{Harness: to, Model: msg.Model, Effort: protocol.Deref(msg.Effort)})
	}
	_, err = chat.Model(ctx, msg.SessionID, msg.Model, protocol.Deref(msg.Effort))
	return chatAnswer{}, err
}

// newChatHarness is the harness a new chat runs when its launch names none: new_chat_harness, else the first harness offered
// that runs in a chat.
func (d *Daemon) newChatHarness() string {
	if id := harnessID(d.setting(setting.NewChatHarness)); id != "" {
		return id
	}
	for _, h := range d.harnesses() {
		if d.offered(h.ID, harness.Chat) {
			return h.ID
		}
	}
	return ""
}

// takeNewChatDefault gives a chat launch that names no harness the new chat default: new_chat_harness, and
// new_chat_model and new_chat_effort where the launch names no model or effort.
func (d *Daemon) takeNewChatDefault(msg *protocol.SpawnSessionMessage) {
	if harnessID(msg.Agent) != "" || protocol.Deref(msg.Kind) != protocol.SessionKindChat {
		return
	}
	msg.Agent = d.newChatHarness()
	for field, key := range map[**string]*setting.Setting{&msg.Model: setting.NewChatModel, &msg.Effort: setting.NewChatEffort} {
		if strings.TrimSpace(protocol.Deref(*field)) == "" {
			if value := strings.TrimSpace(d.setting(key)); value != "" {
				*field = protocol.Ptr(value)
			}
		}
	}
}

func (d *Daemon) validateNewChatHarness(value string) error {
	if id := harnessID(value); id != "" {
		_, err := d.adapter(id, harness.Chat)
		return err
	}
	return nil
}
