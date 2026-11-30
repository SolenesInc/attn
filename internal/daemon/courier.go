package daemon

import (
	"context"
	"errors"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness/appserver"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"golang.org/x/crypto/ssh"
)

const courierLeftProfile = "the chat is not in the selected profile"

type heldCourier struct {
	route   bridge.CourierHold
	profile string
}

func (d *Daemon) chatProfile(client *wsClient, id protocol.SessionID) (string, error) {
	session := d.store.Get(id)
	if session == nil || session.ProfileID != client.selectedProfile() {
		return "", appserver.NoChat(id)
	}
	return session.ProfileID, nil
}

func courierOrder(id string) protocol.TerminalID { return protocol.TerminalID("courier/" + id) }

func (d *Daemon) handleChatWatch(client *wsClient, msg *protocol.ChatWatchMessage) {
	profile, err := d.chatProfile(client, msg.SessionID)
	if err != nil {
		d.sendToClient(client, protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: msg.Courier, Reason: err.Error()})
		return
	}
	d.offPumpInTerminalOrder(client, courierOrder(msg.Courier), func() { d.watchChat(client, msg, profile) })
}

func (d *Daemon) watchChat(client *wsClient, msg *protocol.ChatWatchMessage, profile string) {
	id := msg.Courier
	inProfile := func() bool { return client.selectedProfile() == profile }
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
			event := protocol.CourierEvent{Event: protocol.EventCourier, Courier: id, N: m.N, Load: m.Load}
			if m.Fresh {
				event.Fresh = protocol.Ptr(true)
			}
			d.sendToClient(client, event)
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
		client.couriers[id] = heldCourier{route: route, profile: profile}
	}
	client.courierMu.Unlock()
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
	open := func(ctx context.Context) (courier.Source, error) { return d.appServer.Timeline(ctx, session) }
	channel, err := d.couriers.Carry(string(session)+"/"+id, resume, screen, open)
	if err != nil {
		return nil, err
	}
	return channel, nil
}

func (d *Daemon) courierBridgeHandler(conn *bridge.Conn, incoming ssh.NewChannel) {
	if !d.life.Go("bridgeCourier", func() {
		if err := conn.ServeCourier(d.life.Context(), incoming, func(req bridge.CourierRequest, screen courier.Screen) (bridge.CourierHold, error) {
			if err := d.awaitRecovered(); err != nil {
				return nil, err
			}
			return d.carryCourier(req.Session, req.Courier, req.Resume, screen)
		}); err != nil {
			d.logf("outpost courier: %v", err)
		}
	}) {
		_ = incoming.Reject(ssh.ResourceShortage, "daemon is stopping")
	}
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

func (d *Daemon) handleChatRowsWS(client *wsClient, msg *protocol.ChatRowsMessage) {
	profile, err := d.chatProfile(client, msg.SessionID)
	if err != nil {
		d.sendToClient(client, &protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, RequestID: msg.RequestID, Error: protocol.Ptr(err.Error())})
		return
	}
	d.life.Go("handleChatRowsWS", func() {
		result, err := Call[protocol.ChatRowsResultMessage](d.life.Context(), d.router(), *msg)
		if err != nil {
			result = protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, Error: protocol.Ptr(err.Error())}
		}
		if client.selectedProfile() != profile {
			return
		}
		result.RequestID = msg.RequestID
		d.sendToClient(client, &result)
	})
}

func (d *Daemon) readChatRows(ctx context.Context, msg protocol.ChatRowsMessage) (protocol.ChatRowsResultMessage, error) {
	page, err := d.appServer.ChatRows(ctx, msg.SessionID, msg.From, msg.To, msg.Limit, msg.Work)
	if err != nil {
		return protocol.ChatRowsResultMessage{}, err
	}
	return protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, Success: true, Page: page}, nil
}
