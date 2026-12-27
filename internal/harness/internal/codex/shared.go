package codex

import (
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/server"
)

const (
	codexID                   = "codex"
	codexServerTerminalPrefix = "codex-server-"
)

func codexServerTerminal(profile string) harness.TerminalID {
	return server.TerminalID(codexServerTerminalPrefix, profile)
}
