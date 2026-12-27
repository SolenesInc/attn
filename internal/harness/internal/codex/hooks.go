package codex

import (
	"github.com/victorarias/attn/internal/harness"
)

type CodexSetting struct {
	Key   string
	Value any
}

func CodexAgentToolServer(url string, auth CodexSetting) []CodexSetting {
	const key = "mcp_servers.attn."
	settings := []CodexSetting{
		{key + "url", url},
		{key + auth.Key, auth.Value},
	}
	for _, tool := range harness.ApprovedAgentTools {
		settings = append(settings, CodexSetting{key + "tools." + tool + ".approval_mode", "approve"})
	}
	return settings
}
