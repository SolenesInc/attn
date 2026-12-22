package daemon

import (
	"context"
	"errors"
	"fmt"
	"sync"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

const courierLeftProfile = "the chat is not in the selected profile"

type heldCourier struct {
	route   bridge.CourierHold
	profile string
	session protocol.SessionID
}

type chatWatches struct {
	daemon    *Daemon
	client    terminalClient
	sendFrame func(frame []byte)
	sendEnded func(protocol.CourierEndedEvent)
	opened    func()

	mu       sync.Mutex
	couriers map[string]heldCourier
}

func (d *Daemon) newChatWatches(client terminalClient, sendFrame func([]byte), sendEnded func(protocol.CourierEndedEvent), opened func()) *chatWatches {
	return &chatWatches{daemon: d, client: client, sendFrame: sendFrame, sendEnded: sendEnded, opened: opened, couriers: make(map[string]heldCourier)}
}

func courierOrder(id string) protocol.TerminalID { return protocol.TerminalID("courier/" + id) }

func (w *chatWatches) watch(ctx context.Context, profile string, msg protocol.ChatWatchMessage) {
	if len(msg.Courier) > protocol.MaxFrameID {
		w.ended(msg.Courier, fmt.Sprintf("a courier id is at most %d bytes", protocol.MaxFrameID), "")
		return
	}
	chatProfile, err := w.daemon.chatProfileFor(profile, msg.SessionID)
	if err != nil {
		w.ended(msg.Courier, err.Error(), "")
		return
	}
	w.daemon.offPumpInTerminalOrder(w.client, courierOrder(msg.Courier), func() { w.open(ctx, chatProfile, msg) })
}

func (w *chatWatches) ended(id, reason, outpost string) {
	event := protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: id, Reason: reason}
	if outpost != "" {
		event.Outpost = protocol.Ptr(outpost)
	}
	w.sendEnded(event)
}

func (w *chatWatches) open(ctx context.Context, profile string, msg protocol.ChatWatchMessage) {
	id := msg.Courier
	inProfile := func() bool { return ctx.Err() == nil }
	outpost := w.daemon.sessionPlace(msg.SessionID).Outpost()
	var route bridge.CourierHold
	forget := func(reason, outpost string) {
		w.mu.Lock()
		if w.couriers[id].route == route {
			delete(w.couriers, id)
		}
		w.mu.Unlock()
		if inProfile() {
			w.ended(id, reason, outpost)
		}
	}
	screen := courier.Screen{
		Send: func(m courier.Message) {
			if !inProfile() {
				return
			}
			frame, err := protocol.EncodeCourierFrame(protocol.CourierFrame{Courier: id, N: m.N, Fresh: m.Fresh, Load: m.Deflated})
			if err != nil {
				w.daemon.logf("courier %s: %v", id, err)
				return
			}
			w.sendFrame(frame)
		},
		End:  func(reason string) { forget(reason, "") },
		Lost: func(reason string) { forget(reason, outpost) },
	}
	carried, err := w.daemon.router().Courier(msg, screen)
	if err != nil {
		if !inProfile() {
			w.ended(id, courierLeftProfile, "")
			return
		}
		away := ""
		if _, unreachable := errors.AsType[*outpostUnreachableError](err); unreachable {
			away = outpost
		}
		w.ended(id, err.Error(), away)
		return
	}
	pausepoint.At(pausepoint.ChatWatchCarried)
	w.mu.Lock()
	route = carried
	left := w.couriers == nil
	outside := !inProfile()
	previous := w.couriers[id].route
	if !left && !outside {
		w.couriers[id] = heldCourier{route: route, profile: profile, session: msg.SessionID}
	}
	w.mu.Unlock()
	if !left && !outside {
		w.opened()
	}
	switch {
	case left:
		route.Leave()
	case outside:
		route.Close()
		w.ended(id, courierLeftProfile, "")
	case previous != nil:
		previous.Leave()
	}
}

func (w *chatWatches) ack(id string, applied int) {
	w.inOrder(id, func() {
		if route := w.route(id, false); route != nil {
			route.Ack(applied)
		}
	})
}

func (w *chatWatches) close(id string) {
	w.inOrder(id, func() {
		if route := w.route(id, true); route != nil {
			route.Close()
		}
	})
}

func (w *chatWatches) inOrder(id string, command func()) {
	if !w.client.commandOrder().queueBehindRunning(courierOrder(id), command) {
		command()
	}
}

func (w *chatWatches) route(id string, forget bool) bridge.CourierHold {
	w.mu.Lock()
	defer w.mu.Unlock()
	route := w.couriers[id].route
	if forget {
		delete(w.couriers, id)
	}
	return route
}

func (w *chatWatches) leave() {
	w.mu.Lock()
	couriers := w.couriers
	w.couriers = nil
	w.mu.Unlock()
	for _, held := range couriers {
		held.route.Leave()
	}
}

func (w *chatWatches) endOutside(profile string) {
	w.mu.Lock()
	outside := make(map[string]bridge.CourierHold)
	for id, held := range w.couriers {
		if held.profile != profile {
			outside[id] = held.route
			delete(w.couriers, id)
		}
	}
	w.mu.Unlock()
	for id, route := range outside {
		route.Close()
		w.ended(id, courierLeftProfile, "")
	}
}

func (w *chatWatches) sessions() []protocol.SessionID {
	w.mu.Lock()
	defer w.mu.Unlock()
	sessions := make([]protocol.SessionID, 0, len(w.couriers))
	for _, held := range w.couriers {
		sessions = append(sessions, held.session)
	}
	return sessions
}

func (w *chatWatches) rows(ctx context.Context, profile string, msg protocol.ChatRowsMessage, failed func(error)) {
	request := protocol.Deref(msg.RequestID)
	if len(request) > protocol.MaxFrameID {
		failed(fmt.Errorf("a chat_rows request id is at most %d bytes", protocol.MaxFrameID))
		return
	}
	if _, err := w.daemon.chatProfileFor(profile, msg.SessionID); err != nil {
		failed(err)
		return
	}
	w.daemon.life.Go("chatRows", func() {
		rows, err := Call[chatRows](ctx, w.daemon.router(), msg)
		pausepoint.At(pausepoint.ChatRowsRead)
		if ctx.Err() != nil {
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
		w.sendFrame(frame)
	})
}
