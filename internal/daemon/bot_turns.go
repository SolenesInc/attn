package daemon

import (
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func (d *Daemon) subscribeBotTurns() {
	d.home.botTurnsUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactSessionStateChanged}, func(ev bus.Event) {
		session := protocol.SessionID(ev.Subject)
		if d.monitors().monitor(session).Policy().Bot {
			d.life.Go("botRunEnded", func() { d.botRunEnded(session, ev) })
		}
	})
}

func (d *Daemon) unsubscribeBotTurns() {
	if d.home.botTurnsUnsubscribe != nil {
		d.home.botTurnsUnsubscribe()
		d.home.botTurnsUnsubscribe = nil
	}
}

func (d *Daemon) botRunEnded(session protocol.SessionID, ev bus.Event) {
	view, ok := d.sessionEventView(session, ev)
	if !ok || !turnOwed(view) {
		return
	}
	switch view.State.V.State {
	case protocol.SessionStateIdle, protocol.SessionStateWaitingInput:
	default:
		return
	}
	b, ok := d.botOfSession(session)
	if !ok {
		return
	}
	line := bot.FirstLine(d.lastAssistantMessage(d.life.Context(), session))
	if line == "" && view.State.V.State == protocol.SessionStateIdle {
		if live, hasLive := d.sessionRuntimeView(session); hasLive && (!turnOwed(live) || !live.Turn.V.OpenedAt.Equal(view.Turn.V.OpenedAt) || live.State.V.State != protocol.SessionStateIdle) {
			return
		}
		if err := d.closeTurn(session, sessionmonitor.Settle); err != nil {
			d.logf("bots: settle the chat of %s, which has no reply: %v", b.Name, err)
		}
		return
	}
	if line != b.LastLine {
		written, err := d.store.SetBotLastLine(session, line, busFact(FactBotChanged, b.ID))
		if err != nil {
			d.logf("bots: keep the last line of %s: %v", b.Name, err)
		}
		if written {
			d.announceCommitted()
		}
	}
	d.settleSeenBotChats()
}

func turnOwed(view sessionmonitor.View) bool {
	return view.Turn.V.OpenedAt.After(view.Turn.V.SettledAt)
}

func (d *Daemon) botChatSeen(session protocol.SessionID) bool {
	return d.seenChats()[session]
}

func (d *Daemon) seenChats() map[protocol.SessionID]bool {
	seen := map[protocol.SessionID]bool{}
	if d.wsHub == nil {
		return seen
	}
	d.wsHub.ForEachClient(func(client *wsClient) {
		if !client.presenceReport().Visible {
			return
		}
		client.courierMu.Lock()
		for _, held := range client.couriers {
			seen[held.session] = true
		}
		client.courierMu.Unlock()
	})
	return seen
}

func (d *Daemon) settleSeenBotChats() {
	for session := range d.seenChats() {
		if !d.monitors().monitor(session).Policy().Bot {
			continue
		}
		view, ok := d.sessionRuntimeView(session)
		if !ok || view.State.V.State != protocol.SessionStateIdle || !turnOwed(view) {
			continue
		}
		if err := d.closeTurn(session, sessionmonitor.Settle); err != nil {
			d.logf("bots: settle the seen chat %s: %v", session, err)
		}
	}
}
