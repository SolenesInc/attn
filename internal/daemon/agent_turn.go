package daemon

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) agentTurn(sessionID protocol.SessionID, action protocol.AgentTurnAction) (protocol.AgentTurnOutcome, error) {
	result, err := d.monitorCommand(sessionID, "agent_turn", time.Time{}, action)
	return protocol.Deref(result.Outcome), err
}

func (d *Daemon) inNotificationRun(sessionID protocol.SessionID) bool {
	view, ok := d.committedSessionView(sessionID)
	return ok && view.NotificationRun.V
}
