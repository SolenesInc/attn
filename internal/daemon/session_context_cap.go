package daemon

import (
	"fmt"

	"github.com/victorarias/attn/internal/harness"

	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) handleSetSessionContextWindowCap(client *wsClient, msg *protocol.SetSessionContextWindowCapMessage) {
	err := d.setSessionContextWindowCap(msg.SessionID, msg.Cap)
	result := protocol.SessionContextWindowCapResultMessage{
		Event:     protocol.EventSessionContextWindowCapResult,
		SessionID: msg.SessionID,
		Cap:       msg.Cap,
		Success:   err == nil,
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, result)
}

func (d *Daemon) setSessionContextWindowCap(sessionID protocol.SessionID, cap int) error {
	if d == nil || d.store == nil {
		return fmt.Errorf("store unavailable")
	}
	id := protocol.TrimID(sessionID)
	if id == "" {
		return fmt.Errorf("missing session_id")
	}
	profileID, err := d.store.SessionProfileID(id)
	var session *protocol.Session
	if err == nil {
		session = d.profileStore(profileID).GetSession(id)
	}
	if session == nil {
		return fmt.Errorf("session not found")
	}
	if cap != 0 {
		if cap < contextWindowCapMin || cap > contextWindowCapMax {
			return fmt.Errorf("context window cap must be 0 (no cap) or between %d and %d tokens; got %d", contextWindowCapMin, contextWindowCapMax, cap)
		}
	}
	if err := d.harnessOf(harnessID(session.Agent)).Accept(d.factsOrNone(harnessID(session.Agent), session.Kind), harness.Request{ContextCap: true}); err != nil {
		return err
	}
	if protocol.Deref(session.ContextWindowCap) == cap {
		return nil
	}
	if !d.profileStore(profileID).SetSessionContextWindowCap(id, cap) {
		return fmt.Errorf("persist context-window cap failed")
	}
	d.publishFact(FactSessionCapChanged, string(id), nil)
	if d.sessionHasLiveWorker(id) {
		d.life.Go("reloadSessionAgent", func() { d.reloadSessionAgent(id) })
	}
	return nil
}
