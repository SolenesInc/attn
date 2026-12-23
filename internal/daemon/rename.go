package daemon

import (
	"fmt"
	"net"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) handleRenameSession(client *wsClient, msg *protocol.RenameSessionMessage) {
	err := d.renameSession(msg, "")
	d.sendRenameResult(client, protocol.CmdRenameSession, protocol.TrimID(msg.SessionID), err)
	d.answerCommand(client, msg.RequestID, err)
}

func (d *Daemon) handleRenameSessionConn(conn net.Conn, msg *protocol.RenameSessionMessage) {
	if err := d.renameSession(msg, ""); err != nil {
		d.sendError(conn, err.Error())
		return
	}
	d.sendOK(conn)
}

func (d *Daemon) renameSession(msg *protocol.RenameSessionMessage, by protocol.SessionID) error {
	sessionID := protocol.TrimID(msg.SessionID)
	label := strings.TrimSpace(msg.Label)
	if sessionID == "" {
		return fmt.Errorf("missing session_id")
	}
	if n := len([]rune(label)); n > maxSessionNameRunes {
		return fmt.Errorf("name %q is %d characters, over the %d-character limit", label, n, maxSessionNameRunes)
	}
	profileID, err := d.store.SessionProfileID(sessionID)
	ps := d.profileStore(profileID)
	var session *protocol.Session
	if err == nil {
		session = ps.GetSession(sessionID)
	}
	if session == nil {
		return fmt.Errorf("session not found: %s", sessionID)
	}
	if label == "" && session.Agent != protocol.AgentShellValue {
		return fmt.Errorf("name cannot be empty for an agent; only shell terminals have automatic titles")
	}
	if b, ok := d.botOfSession(sessionID); ok {
		_, err := d.setBot(d.life.Context(), b.ProfileID, b.ID, botChange{BotChange: store.BotChange{Name: &label}})
		return err
	}
	if chat, ok := d.routineChatOfSession(sessionID); ok {
		routine, err := d.routineByID(chat.ProfileID, chat.Routine, false)
		if err == nil {
			_, err = d.setRoutine(d.life.Context(), routineScope{profile: chat.ProfileID, by: by}, routine, routineChange{name: &label})
		}
		return err
	}
	if err := ps.UpdateSessionLabel(sessionID, label, busFact(FactSessionRenamed, string(sessionID))); err != nil {
		return err
	}
	session.Label = label
	d.announceCommitted()
	d.linkRenamed(sessionID, label)
	return nil
}

func (d *Daemon) sendRenameResult(client *wsClient, cmd string, id protocol.SessionID, err error) {
	result := protocol.RenameResultMessage{
		Event:   protocol.EventRenameResult,
		Cmd:     cmd,
		ID:      id,
		Success: err == nil,
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, result)
}
