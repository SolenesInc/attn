package statemarker

import (
	"github.com/victorarias/attn/internal/protocol"
)

func States() []string {
	return []string{protocol.StateWaitingInput, protocol.StateIdle}
}
