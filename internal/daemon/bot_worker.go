package daemon

import (
	"context"
	"fmt"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const workerCardPrefix = "worker/"

func (d *Daemon) botOfWorker(source *protocol.Session) protocol.SessionID {
	if source == nil || !d.on(setting.SpikeBotWorkerTiles) || !d.chat(source) || d.crewMemberBoundTo(source.ID) == "" {
		return ""
	}
	return source.ID
}

func (d *Daemon) postWorkerCard(bot protocol.SessionID, worker *protocol.Session) {
	chat, err := d.chatOf(bot)
	if err != nil {
		d.logf("worker card for %s: %v", worker.ID, err)
		return
	}
	text := fmt.Sprintf("Started a worker: %s", worker.Label)
	if err := chat.Post(context.Background(), bot, workerCardPrefix+string(worker.ID), text); err != nil {
		d.logf("worker card for %s: %v", worker.ID, err)
		return
	}
	d.logf("worker card: posted %s into %s", worker.ID, bot)
}

func (d *Daemon) giveTerminalATile(client *wsClient, sessionID protocol.SessionID, beside *launchPlacement) error {
	if beside == nil || d.hidden(sessionID) {
		return nil
	}
	if _, placed, err := d.store.SessionPlacement(sessionID); err != nil || placed {
		return err
	}
	terminal := d.primaryTerminal(sessionID)
	session := d.store.Get(sessionID)
	if terminal == "" || session == nil {
		return fmt.Errorf("session %s has no terminal to show", sessionID)
	}
	placement := *beside
	placement.terminal, placement.focus = terminal, true
	return d.placeAnnouncing(session, &placement, client, "").err
}
