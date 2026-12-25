package daemon

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) subscribeBotTurns() {
	d.home.botTurnsUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactSessionStateChanged, FactAskClosed}, func(ev bus.Event) {
		if ev.Name == FactAskClosed {
			d.life.Go("botQuestionClosed", func() { d.botQuestionClosed(ev.Subject) })
			return
		}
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
	if !ok {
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
	if !turnOwed(view) {
		d.showOpenQuestion(b)
		return
	}
	said := d.botLastSaid(d.life.Context(), session)
	d.keepBotLastLine(b, said.row)
	if said.line.Text == "" && view.State.V.State == protocol.SessionStateIdle {
		if live, hasLive := d.sessionRuntimeView(session); hasLive && (!turnOwed(live) || !live.Turn.V.OpenedAt.Equal(view.Turn.V.OpenedAt) || live.State.V.State != protocol.SessionStateIdle) {
			return
		}
		if err := d.closeTurn(session, sessionmonitor.Settle); err != nil {
			d.logf("bots: settle the chat of %s, which has no reply: %v", b.Name, err)
		}
		return
	}
	d.settleSeenBotChats()
}

// showOpenQuestion opens the resting bot's turn for a question that the user has not seen, where no reply opened it.
func (d *Daemon) showOpenQuestion(b bot.Bot) {
	session := protocol.SessionID(b.SessionID)
	said := d.botLastSaid(d.life.Context(), session)
	view, ok := d.sessionRuntimeView(session)
	if !said.asks || !ok || view.State.V.State != protocol.SessionStateIdle {
		return
	}
	d.keepBotLastLine(b, said.row)
	if turnOwed(view) || !said.at.After(view.Turn.V.SettledAt) || d.botChatSeen(session) {
		return
	}
	if _, err := d.monitorCommand(session, "surface", time.Time{}, ""); err != nil {
		d.logf("bots: open the turn of %s for its question: %v", b.Name, err)
	}
}

func (d *Daemon) botQuestionClosed(askID string) {
	b, ok := d.botThatAsked(askID)
	if !ok {
		return
	}
	session := protocol.SessionID(b.SessionID)
	said := d.botLastSaid(d.life.Context(), session)
	d.keepBotLastLine(b, said.row)
	view, ok := d.sessionRuntimeView(session)
	if !ok || view.State.V.State != protocol.SessionStateIdle || !turnOwed(view) || said.at.After(view.Turn.V.SettledAt) {
		return
	}
	if err := d.closeTurn(session, sessionmonitor.Settle); err != nil {
		d.logf("bots: settle the chat of %s, whose question closed: %v", b.Name, err)
	}
}

// botThatAsked finds the bot by its card, because a withdrawn ask is gone from the store.
func (d *Daemon) botThatAsked(askID string) (bot.Bot, bool) {
	bots, err := d.store.AllBots()
	if err != nil {
		d.logf("bots: find who asked %s: %v", askID, err)
		return bot.Bot{}, false
	}
	log, err := d.chatLog()
	if err != nil {
		return bot.Bot{}, false
	}
	for _, b := range bots {
		_, placed, err := log.Chat(b.SessionID).Entry(d.life.Context(), chatlog.CardEntry+botAskCards+askID)
		if err != nil {
			d.logf("bots: look for the ask %s in the chat of %s: %v", askID, b.Name, err)
		}
		if placed {
			return b, true
		}
	}
	return bot.Bot{}, false
}

func (d *Daemon) asksStill(askID string) bool {
	_, err := d.store.GetOpenAsk(askID)
	if err != nil && !errors.Is(err, store.ErrAskNotOpen) {
		d.logf("bots: read the ask %s: %v", askID, err)
	}
	return err == nil
}

func (d *Daemon) keepBotLastLine(b bot.Bot, line bot.Line) {
	if line.Equal(b.LastLine) {
		return
	}
	written, err := d.store.SetBotLastLine(protocol.SessionID(b.SessionID), line, busFact(FactBotChanged, b.ID))
	if err != nil {
		d.logf("bots: keep the last line of %s: %v", b.Name, err)
	}
	if written {
		d.announceCommitted()
	}
}

type botSaid struct {
	line bot.Line
	row  bot.Line
	asks bool
	card string
	seq  int64
	at   time.Time
}

func (d *Daemon) failedRunIsNewest(ctx context.Context, session protocol.SessionID, said botSaid) bool {
	if said.card == "" {
		return false
	}
	log, err := d.chatLog()
	if err != nil {
		return false
	}
	ended, err := log.Chat(string(session)).ShownEndAfter(ctx, said.seq)
	if err != nil {
		d.logf("bots: read whether a run of the chat %s ended after its newest card: %v", session, err)
		return false
	}
	return !ended
}

// saidEarlier tells whether a run that shows has ended after the one that wrote the text said. A compaction ends too, and
// is no run.
func (d *Daemon) saidEarlier(ctx context.Context, session protocol.SessionID, said botSaid) bool {
	if said.card != "" || said.seq == 0 {
		return false
	}
	log, err := d.chatLog()
	if err != nil {
		return false
	}
	chat := log.Chat(string(session))
	own, ended, err := chat.First(ctx, said.seq, chatlog.KindEnd)
	for end := own; err == nil && ended; {
		if end, ended, err = chat.First(ctx, end.Seq, chatlog.KindEnd); err != nil || !ended || end.Data.(chatlog.End).Outcome == chatlog.NoReply {
			continue
		}
		var run chatlog.Read
		if run, err = chat.RunBefore(ctx, end.Seq); err == nil && len(run.Entries) > 0 {
			return true
		}
	}
	if err != nil {
		d.logf("bots: read whether a run of the chat %s ended after its newest text: %v", session, err)
	}
	return false
}

func (d *Daemon) botLastSaid(ctx context.Context, session protocol.SessionID) botSaid {
	log, err := d.chatLog()
	if err != nil {
		return botSaid{}
	}
	speaksInRow := func(key string) bool {
		askID, asks := strings.CutPrefix(key, botAskCards)
		return strings.HasPrefix(key, routineRunCards) || asks && d.asksStill(askID)
	}
	record := log.Chat(string(session))
	last, _, err := record.LastSaid(ctx, func(key string) bool {
		return strings.HasPrefix(key, unstartedRunCards) || speaksInRow(key)
	})
	if err != nil {
		d.logf("bots: read what the chat %s said last: %v", session, err)
	}
	said := saidBy(last)
	if !strings.HasPrefix(last.ID, chatlog.CardEntry+unstartedRunCards) {
		said.row = said.line
		return said
	}
	inRow, _, err := record.LastSaid(ctx, speaksInRow)
	if err != nil {
		d.logf("bots: read what the row of the chat %s says: %v", session, err)
	}
	said.row = saidBy(inRow).line
	return said
}

func saidBy(last chatlog.Entry) botSaid {
	switch said := last.Data.(type) {
	case chatlog.Card:
		return botSaid{line: bot.Line{Text: said.Text}, asks: strings.HasPrefix(last.ID, chatlog.CardEntry+botAskCards), card: last.ID, seq: last.Seq, at: time.UnixMilli(said.At)}
	case chatlog.Assistant:
		return botSaid{line: bot.FirstLine(statemarker.Strip(said.Text)), seq: last.Seq, at: time.UnixMilli(said.At)}
	}
	return botSaid{}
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
		for _, session := range client.chats.sessions() {
			seen[session] = true
		}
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
