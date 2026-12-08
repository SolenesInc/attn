package daemon

import (
	"context"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) registerServerChatParts(parts map[string]machinePart) {
	runs(parts, false, d.approveChat)
	runs(parts, false, d.backgroundChat)
	runs(parts, false, d.stopChatJob)
}

func (d *Daemon) serverChatOf(session protocol.SessionID) (harness.ServerChat, error) {
	chat, ok := harness.As[harness.ServerChat](d.harnessOf(d.agentOf(session)))
	if !ok {
		return nil, harness.NoChat(session)
	}
	return chat, nil
}

func (d *Daemon) approveChat(ctx context.Context, msg protocol.ChatApproveMessage) (chatAnswer, error) {
	chat, err := d.serverChatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	accepted, err := chat.Approve(ctx, msg.SessionID, msg.Approval, msg.Allow)
	return chatAnswer{Accepted: &accepted}, err
}

func (d *Daemon) backgroundChat(ctx context.Context, msg protocol.ChatBackgroundMessage) (chatAnswer, error) {
	chat, err := d.serverChatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	moved, held, err := chat.Background(ctx, msg.SessionID)
	return chatAnswer{Moved: moved, Held: held}, err
}

func (d *Daemon) stopChatJob(ctx context.Context, msg protocol.ChatJobStopMessage) (chatAnswer, error) {
	chat, err := d.serverChatOf(msg.SessionID)
	if err != nil {
		return chatAnswer{}, err
	}
	return chatAnswer{}, chat.JobStop(ctx, msg.SessionID, protocol.Deref(msg.Job), msg.RequestID)
}
