package daemon

import (
	"context"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) chatProfileFor(profile string, id protocol.SessionID) (string, error) {
	session := d.profileStore(profile).GetSession(id)
	if session == nil {
		return "", harness.NoChat(id)
	}
	return session.ProfileID, nil
}

func (d *Daemon) chatOf(id protocol.SessionID) (harness.ChatAdapter, error) {
	session := d.store.Get(id)
	if !d.chat(session) {
		return nil, harness.NoChat(id)
	}
	chat := d.harnessOf(session.Agent).Chat
	if chat == nil {
		return nil, harness.NoChat(id)
	}
	return chat, nil
}

func (d *Daemon) desktopChatWatches(client *wsClient) *chatWatches {
	return d.newChatWatches(client,
		func(frame []byte) { d.sendOutbound(client, outboundMessage{kind: messageKindBinary, payload: frame}) },
		func(ended protocol.CourierEndedEvent) { d.sendToClient(client, ended) },
		d.settleSeenBotChats)
}

func (d *Daemon) registerChatCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdChatWatch, holdsClientThenQueues, servedInRecovery, d.handleChatWatch).quiet()
	onApp(commands, protocol.CmdChatRows, holdsClient, servedInRecovery, d.handleChatRowsWS).quiet()
	onApp(commands, protocol.CmdCourierAck, holdsClient, servedInRecovery, func(client *wsClient, msg *protocol.CourierAckMessage) {
		client.chats.ack(msg.Courier, msg.Applied)
	}).quiet()
	onApp(commands, protocol.CmdCourierClose, holdsClient, servedInRecovery, func(client *wsClient, msg *protocol.CourierCloseMessage) {
		client.chats.close(msg.Courier)
	}).quiet()
	onApp(commands, protocol.CmdApprovalRules, holdsClient, servedInRecovery, d.handleApprovalRules).quiet()
	onApp(commands, protocol.CmdApprovalRuleRevoke, holdsClient, servedInRecovery, d.handleApprovalRuleRevoke)
}

func (d *Daemon) handleChatWatch(client *wsClient, msg *protocol.ChatWatchMessage) {
	profileCtx, selected := client.profileContext()
	client.chats.watch(profileCtx, selected, *msg)
}

func (d *Daemon) handleChatRowsWS(client *wsClient, msg *protocol.ChatRowsMessage) {
	profileCtx, selected := client.profileContext()
	client.chats.rows(profileCtx, selected, *msg, func(err error) {
		d.sendToClient(client, &protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, RequestID: msg.RequestID, Error: err.Error()})
	})
}

func (d *Daemon) carryCourier(session protocol.SessionID, id string, resume *int, screen courier.Screen) (bridge.CourierHold, error) {
	open := func(ctx context.Context) (courier.Source, error) {
		chat, err := d.chatOf(session)
		if err != nil {
			return nil, err
		}
		return chat.Timeline(ctx, session)
	}
	channel, err := d.couriers.Carry(string(session)+"/"+id, resume, screen, open)
	if err != nil {
		return nil, err
	}
	return channel, nil
}

func (d *Daemon) courierBridgeHandler(conn *bridge.Conn, incoming bridge.NewChannel) {
	d.serveOutpostChannel(conn, incoming, "bridgeCourier", func(ctx context.Context, _ *bridgeSession) {
		if err := conn.ServeCourier(ctx, incoming, func(req bridge.CourierRequest, screen courier.Screen) (bridge.CourierHold, error) {
			if err := d.awaitRecovered(); err != nil {
				return nil, err
			}
			return d.carryCourier(req.Session, req.Courier, req.Resume, screen)
		}); err != nil {
			d.logf("outpost courier: %v", err)
		}
	})
}

type chatRows struct {
	Page []byte `json:"page"`
}

func (d *Daemon) readChatRows(ctx context.Context, msg protocol.ChatRowsMessage) (chatRows, error) {
	chat, err := d.chatOf(msg.SessionID)
	if err != nil {
		return chatRows{}, err
	}
	page, err := chat.Rows(ctx, msg.SessionID, harness.RowsQuery{From: msg.From, To: msg.To, Limit: msg.Limit, Work: msg.Work, Waiting: protocol.Deref(msg.Waiting)})
	if err != nil {
		return chatRows{}, err
	}
	return chatRows{Page: courier.Deflate(page)}, nil
}
