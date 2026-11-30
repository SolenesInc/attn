package daemon

import (
	"context"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) handleChatWatch(client *wsClient, msg *protocol.ChatWatchMessage) {
	id := msg.Courier
	ended := func(reason string) {
		d.sendToClient(client, protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: id, Reason: reason})
	}
	if host := d.sessionHost(msg.SessionID); host != "" {
		ended("the chat runs on " + host + ", and a courier does not cross a bridge yet")
		return
	}
	var channel *courier.Channel
	screen := courier.Screen{
		Send: func(m courier.Message) {
			event := protocol.CourierEvent{Event: protocol.EventCourier, Courier: id, N: m.N, Load: m.Load}
			if m.Fresh {
				event.Fresh = protocol.Ptr(true)
			}
			d.sendToClient(client, event)
		},
		End: func(reason string) {
			client.courierMu.Lock()
			if client.couriers[id] == channel {
				delete(client.couriers, id)
			}
			client.courierMu.Unlock()
			ended(reason)
		},
	}
	session := msg.SessionID
	open := func(ctx context.Context) (courier.Source, error) { return d.appServer.Timeline(ctx, session) }
	carried, err := d.couriers.Carry(string(session)+"/"+id, msg.Resume, screen, open)
	if err != nil {
		ended(err.Error())
		return
	}
	client.courierMu.Lock()
	channel = carried
	client.couriers[id] = channel
	client.courierMu.Unlock()
}

func (d *Daemon) handleCourierAck(client *wsClient, msg *protocol.CourierAckMessage) {
	if channel := client.courier(msg.Courier, false); channel != nil {
		channel.Ack(msg.Applied)
	}
}

func (d *Daemon) handleCourierClose(client *wsClient, msg *protocol.CourierCloseMessage) {
	if channel := client.courier(msg.Courier, true); channel != nil {
		channel.Close()
	}
}

func (c *wsClient) courier(id string, forget bool) *courier.Channel {
	c.courierMu.Lock()
	defer c.courierMu.Unlock()
	channel := c.couriers[id]
	if forget {
		delete(c.couriers, id)
	}
	return channel
}

func (d *Daemon) leaveCouriers(client *wsClient) {
	client.courierMu.Lock()
	couriers := client.couriers
	client.couriers = make(map[string]*courier.Channel)
	client.courierMu.Unlock()
	for _, channel := range couriers {
		channel.Leave()
	}
}

func (d *Daemon) handleChatRowsWS(client *wsClient, msg *protocol.ChatRowsMessage) {
	d.life.Go("handleChatRowsWS", func() {
		result, err := Call[protocol.ChatRowsResultMessage](d.life.Context(), d.router(), *msg)
		if err != nil {
			result = protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, Error: protocol.Ptr(err.Error())}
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
