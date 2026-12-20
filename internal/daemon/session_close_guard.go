package daemon

import (
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/protocol"
)

var errCrewRosterUnavailable = errors.New("crew roster is unavailable; try again before closing this session")

func (d *Daemon) sessionCloseError(sessionID protocol.SessionID) error {
	if b, ok := d.botOfSession(sessionID); ok && d.botsRefusal() == nil {
		return protocol.Refuse(protocol.RefusalWrongState, "%s's chat closes only when the bot is removed: {attn bot remove %s}", b.Name, b.ID)
	}
	members, _, err := d.readCrewMembers()
	if docstore.IsUndeclaredCollection(err) {
		return nil
	}
	if err != nil {
		d.logf("crew: refusing to close session %s because its crew identity could not be read: %v", sessionID, err)
		return errCrewRosterUnavailable
	}
	for _, member := range members {
		if member.BindingSession == sessionID {
			name := member.Name
			return fmt.Errorf("%s is protected from closing; ask %s to close first", name, name)
		}
	}
	return nil
}
