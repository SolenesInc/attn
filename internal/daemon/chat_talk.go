package daemon

import (
	"context"
	"errors"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
)

type chatAnswer struct{}

func (d *Daemon) registerChatParts(parts map[string]machinePart) {
	runs(parts, false, d.bringChatBack)
	runs(parts, false, d.stopChat)
	runs(parts, false, d.approveChatCall)
	runs(parts, false, d.continueChat)
	runs(parts, false, d.placeChatCard)
	runs(parts, false, d.chooseChatModel)
	runs(parts, false, d.chooseChatPermissionMode)
	runs(parts, false, d.saveSessionAgent)
	runs(parts, false, d.keepApprovalRules)
}

var errGoBackInRust = errors.New("only the Rust daemon goes back in a chat")

func (d *Daemon) bringChatBack(context.Context, protocol.ChatBringBackMessage) (chatAnswer, error) {
	return chatAnswer{}, errGoBackInRust
}

func (d *Daemon) handleChatSend(call appCall, msg *protocol.ChatSendMessage) {
	d.inChatProfile(call, msg.SessionID, msg.RequestID, func(ctx context.Context) (chatAnswer, error) {
		return chatAnswer{}, d.sendToChat(ctx, call.client.selectedProfile(), *msg)
	})
}

func (d *Daemon) sendToChat(ctx context.Context, profileID string, msg protocol.ChatSendMessage) error {
	delivery := sessionmonitor.ComposedInput(msg.RequestID, msg.Text)
	delivery.AfterTurn = protocol.Deref(msg.AfterTurn)
	if strings.TrimSpace(msg.Text) == "/compact" {
		if len(msg.Pictures) > 0 {
			return errors.New("/compact takes no pictures")
		}
		delivery = sessionmonitor.ChatCompactInput(msg.RequestID)
	}
	pictures, err := d.chatPictures(profileID, msg.SessionID, msg.Pictures)
	if err != nil {
		return err
	}
	delivery.Pictures = pictures
	attempt := d.placeDelivery(ctx, msg.SessionID, delivery)
	if attempt.Stage != sessionmonitor.Placed {
		return attempt.Err
	}
	return nil
}

func (d *Daemon) answerChat(call appCall, session protocol.SessionID, request string, msg protocol.Placed) {
	d.inChatProfile(call, session, request, func(ctx context.Context) (chatAnswer, error) {
		return Call[chatAnswer](ctx, d.router(), msg)
	})
}

func (d *Daemon) answerChatCall(ctx context.Context, msg protocol.ChatApproveMessage) (chatAnswer, error) {
	answer, err := Call[chatAnswer](ctx, d.router(), msg)
	if err == nil {
		d.broadcastSessionStateChanged(msg.SessionID)
	}
	return answer, err
}

func (d *Daemon) inChatProfile(call appCall, session protocol.SessionID, request string, answer func(context.Context) (chatAnswer, error)) {
	result := protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: request}
	if _, err := d.chatProfileFor(call.profile, session); err != nil {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(call.client, result)
		return
	}
	_, err := answer(d.life.Context())
	if call.profileEnded.Err() != nil {
		return
	}
	result.Success = err == nil
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(call.client, result)
}

func (d *Daemon) stopChat(ctx context.Context, msg protocol.ChatStopMessage) (chatAnswer, error) {
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	return chatAnswer{}, chat.Interrupt(ctx, msg.SessionID, msg.RequestID, msg.Target)
}

func (d *Daemon) approveChatCall(ctx context.Context, msg protocol.ChatApproveMessage) (chatAnswer, error) {
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	return chatAnswer{}, chat.Approve(ctx, msg.SessionID, msg.Call, harness.Approval{Choice: harness.ApprovalChoice(msg.Choice), Patterns: msg.Patterns, Words: protocol.Deref(msg.Words)})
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

func (d *Daemon) chooseChatPermissionMode(ctx context.Context, msg protocol.ChatPermissionModeMessage) (chatAnswer, error) {
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	return chatAnswer{}, chat.PermissionMode(ctx, msg.SessionID, msg.Mode)
}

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
