package sessionmonitor

import (
	"github.com/victorarias/attn/internal/protocol"
)

func settledState(state protocol.SessionState) bool {
	return state == protocol.SessionStateIdle || state == protocol.SessionStateWaitingInput || state == protocol.SessionStateUnknown
}
