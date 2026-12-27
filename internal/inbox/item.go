package inbox

import (
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type Kind string

const (
	Notice Kind = "maintenance_prompt"
)

const (
	DefaultInboxLimit = 20
	MaxInboxLimit     = 50
)

type Item struct {
	ID     string
	To     who.Address
	Kind   Kind
	Text   string
	Hint   string
	Source string
	Key    string
	Notice *protocol.SupervisorNotice
}
