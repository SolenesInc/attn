package daemon

import (
	"context"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

const courierLeftProfile = "the chat is not in the selected profile"

type heldCourier struct {
	route   bridge.CourierHold
	profile string
	session protocol.SessionID
}

func (d *Daemon) chatProfileFor(profile string, id protocol.SessionID) (string, error) {
	session := d.store.Get(id)
	if session == nil || session.ProfileID != profile {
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

func courierOrder(id string) protocol.TerminalID { return protocol.TerminalID("courier/" + id) }

func (d *Daemon) handleChatWatch(client *wsClient, msg *protocol.ChatWatchMessage) {
	if len(msg.Courier) > protocol.MaxFrameID {
		d.sendToClient(client, protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: msg.Courier, Reason: fmt.Sprintf("a courier id is at most %d bytes", protocol.MaxFrameID)})
		return
	}
	profileCtx, selected := client.profileContext()
	profile, err := d.chatProfileFor(selected, msg.SessionID)
	if err != nil {
		d.sendToClient(client, protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: msg.Courier, Reason: err.Error()})
		return
	}
	d.offPumpInTerminalOrder(client, courierOrder(msg.Courier), func() { d.watchChat(client, msg, profileCtx, profile) })
}

func (d *Daemon) watchChat(client *wsClient, msg *protocol.ChatWatchMessage, profileCtx context.Context, profile string) {
	id := msg.Courier
	inProfile := func() bool { return profileCtx.Err() == nil }
	outpost := d.sessionPlace(msg.SessionID).Outpost()
	ended := func(reason string, away bool) {
		event := protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: id, Reason: reason}
		if away && outpost != "" {
			event.Outpost = protocol.Ptr(outpost)
		}
		d.sendToClient(client, event)
	}
	var route bridge.CourierHold
	forget := func(reason string, away bool) {
		client.courierMu.Lock()
		if client.couriers[id].route == route {
			delete(client.couriers, id)
		}
		client.courierMu.Unlock()
		if inProfile() {
			ended(reason, away)
		}
	}
	screen := courier.Screen{
		Send: func(m courier.Message) {
			if !inProfile() {
				return
			}
			frame, err := protocol.EncodeCourierFrame(protocol.CourierFrame{Courier: id, N: m.N, Fresh: m.Fresh, Load: m.Deflated})
			if err != nil {
				d.logf("courier %s: %v", id, err)
				return
			}
			d.sendOutbound(client, outboundMessage{kind: messageKindBinary, payload: frame})
		},
		End:  func(reason string) { forget(reason, false) },
		Lost: func(reason string) { forget(reason, true) },
	}
	carried, err := d.router().Courier(*msg, screen)
	if err != nil {
		if !inProfile() {
			ended(courierLeftProfile, false)
			return
		}
		_, away := errors.AsType[*outpostUnreachableError](err)
		ended(err.Error(), away)
		return
	}
	pausepoint.At(pausepoint.ChatWatchCarried)
	client.courierMu.Lock()
	route = carried
	gone := client.couriers == nil
	outside := !inProfile()
	previous := client.couriers[id].route
	if !gone && !outside {
		client.couriers[id] = heldCourier{route: route, profile: profile, session: msg.SessionID}
	}
	client.courierMu.Unlock()
	if !gone && !outside {
		d.settleSeenBotChats()
	}
	switch {
	case gone:
		route.Leave()
	case outside:
		route.Close()
		ended(courierLeftProfile, false)
	case previous != nil:
		previous.Leave()
	}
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

func (d *Daemon) handleCourierAck(client *wsClient, msg *protocol.CourierAckMessage) {
	inCourierOrder(client, msg.Courier, func() {
		if route := client.courier(msg.Courier, false); route != nil {
			route.Ack(msg.Applied)
		}
	})
}

func (d *Daemon) handleCourierClose(client *wsClient, msg *protocol.CourierCloseMessage) {
	inCourierOrder(client, msg.Courier, func() {
		if route := client.courier(msg.Courier, true); route != nil {
			route.Close()
		}
	})
}

func inCourierOrder(client *wsClient, id string, command func()) {
	if !client.commandOrder().queueBehindRunning(courierOrder(id), command) {
		command()
	}
}

func (c *wsClient) courier(id string, forget bool) bridge.CourierHold {
	c.courierMu.Lock()
	defer c.courierMu.Unlock()
	route := c.couriers[id].route
	if forget {
		delete(c.couriers, id)
	}
	return route
}

func (d *Daemon) leaveCouriers(client *wsClient) {
	client.courierMu.Lock()
	couriers := client.couriers
	client.couriers = nil
	client.courierMu.Unlock()
	for _, held := range couriers {
		held.route.Leave()
	}
}

func (d *Daemon) endCouriersOutside(client *wsClient, profileID string) {
	client.courierMu.Lock()
	outside := make(map[string]bridge.CourierHold)
	for id, held := range client.couriers {
		if held.profile != profileID {
			outside[id] = held.route
			delete(client.couriers, id)
		}
	}
	client.courierMu.Unlock()
	for id, route := range outside {
		route.Close()
		d.sendToClient(client, protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: id, Reason: courierLeftProfile})
	}
}

type chatRows struct {
	Page []byte `json:"page"`
}

func (d *Daemon) handleChatRowsWS(client *wsClient, msg *protocol.ChatRowsMessage) {
	request := protocol.Deref(msg.RequestID)
	failed := func(err error) {
		d.sendToClient(client, &protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, RequestID: msg.RequestID, Error: err.Error()})
	}
	if len(request) > protocol.MaxFrameID {
		failed(fmt.Errorf("a chat_rows request id is at most %d bytes", protocol.MaxFrameID))
		return
	}
	profileCtx, selected := client.profileContext()
	if _, err := d.chatProfileFor(selected, msg.SessionID); err != nil {
		failed(err)
		return
	}
	d.life.Go("handleChatRowsWS", func() {
		rows, err := Call[chatRows](profileCtx, d.router(), *msg)
		pausepoint.At(pausepoint.ChatRowsRead)
		if profileCtx.Err() != nil {
			return
		}
		if err != nil {
			failed(err)
			return
		}
		frame, err := protocol.EncodeChatRowsFrame(protocol.ChatRowsFrame{RequestID: request, Page: rows.Page})
		if err != nil {
			failed(err)
			return
		}
		d.sendOutbound(client, outboundMessage{kind: messageKindBinary, payload: frame})
	})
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
