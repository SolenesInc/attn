package opencode

import (
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/server"
)

const (
	serverTerminalPrefix = "opencode-server-"
)

func serverTerminal(profile string) harness.TerminalID {
	return server.TerminalID(serverTerminalPrefix, profile)
}
