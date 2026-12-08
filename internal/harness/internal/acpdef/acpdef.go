// Package acpdef holds the harness commands attn runs as attn chats over ACP, as data (D2).
package acpdef

import (
	"path/filepath"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/marks"
)

// Definition is one harness command attn runs as an attn chat over ACP: data, never code (D2).
type Definition struct {
	ID          harness.ID
	DisplayName string
	Logo        harness.Logo
	Provider    harness.Provider
	Executable  harness.Executable
	Args        []string
	Env         []string
	SkillDirs   func(lookupEnv func(string) string, homeDir string) ([]string, error)
	// OwnWork says the agent runs work by itself between prompts, such as after a background command ends, and
	// closes each with a usage_update that carries its cost (F20). Whatever an agent without it sends with no prompt
	// open is not work.
	OwnWork bool
}

// ClaudeChat is Claude Code in a chat, through Zed's claude-agent-acp.
var ClaudeChat = Definition{
	ID:          "claude-chat",
	DisplayName: "Claude",
	Logo:        marks.Claude,
	Provider:    harness.Provider{ID: "claude", Name: "Claude", Logo: marks.Claude},
	Executable:  harness.Executable{Default: "claude-agent-acp", Env: "ATTN_CLAUDE_CHAT_EXECUTABLE"},
	OwnWork:     true,
	SkillDirs: func(_ func(string) string, homeDir string) ([]string, error) {
		return []string{filepath.Join(homeDir, ".claude", "skills")}, nil
	},
}

// CodexChat is Codex in a chat, through codex-acp, which runs a Codex app server of its own.
var CodexChat = Definition{
	ID:          "codex-chat",
	DisplayName: "Codex chat",
	Logo:        marks.Codex,
	Provider:    harness.Provider{ID: "openai", Name: "ChatGPT", Logo: marks.OpenAI},
	Executable:  harness.Executable{Default: "codex-acp", Env: "ATTN_CODEX_CHAT_EXECUTABLE"},
	SkillDirs: func(_ func(string) string, homeDir string) ([]string, error) {
		return []string{filepath.Join(homeDir, ".agents", "skills")}, nil
	},
}

// Definitions are the harness commands attn ships.
var Definitions = []Definition{ClaudeChat, CodexChat}

func (def Definition) Facts() harness.Facts {
	return harness.Facts{
		ID:                    def.ID,
		DisplayName:           def.DisplayName,
		Logo:                  def.Logo,
		Provider:              def.Provider,
		Options:               harness.Options{InitialPrompt: true},
		Executable:            def.Executable,
		SkillDirs:             def.SkillDirs,
		Signals:               harness.Signals{StateAuthority: harness.StateByHarness},
		Recovery:              harness.ByServer,
		Activity:              true,
		ConversationIsSession: true,
		AgentTools:            true,
		Chat:                  true,
	}
}
