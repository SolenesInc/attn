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
	// HTTPTools: the agent takes attn's MCP server over HTTP in its session calls, so its sessions carry attn's tools.
	// agy does though its initialize states no mcpCapabilities.http (F25); pi-acp passes no MCP server to pi.
	HTTPTools bool
	// MarksBackground: the agent marks a command it leaves running on the call's update (claude-agent-acp's
	// _meta.claudeCode.toolResponse.backgroundTaskId), so attn knows when its idle agent may stop. An agent that marks
	// none may run such a command unseen, so its agent never stops for being idle.
	MarksBackground bool
	// InstructionsMeta is the _meta path under which an agent that takes no systemPrompt takes appended
	// instructions as one string (F26).
	InstructionsMeta []string
	// Models and Efforts: the agent offers a session config option of category model, and one of category
	// thought_level, so a chat picks its model and effort. OpenCode 2.4.5 offers a model alone, pi-acp neither.
	Models, Efforts bool
	// Login is the agent's own sign-in for an agent whose initialize lists no auth method of type terminal, as
	// codex-acp 2.13.0 and OpenCode 2.4.5 list none.
	Login *Login
}

// Login is a sign-in command attn runs in a terminal: the executable of harness Of with Args, as Codex chat signs in
// with Codex's own login, or the agent's own executable with Args when Of names none.
type Login struct {
	Of         harness.ID
	Executable harness.Executable
	Args       []string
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
	HTTPTools:       true,
	MarksBackground: true,
	Models:          true,
	Efforts:         true,
}

// agentsSkills is the folder of Agent Skills that codex-acp, agy 1.5.24, OpenCode 2.4.5 and pi 1.3.0 all read.
func agentsSkills(_ func(string) string, homeDir string) ([]string, error) {
	return []string{filepath.Join(homeDir, ".agents", "skills")}, nil
}

// CodexChat is Codex in a chat, through codex-acp, which runs a Codex app server of its own.
var CodexChat = Definition{
	ID:          "codex-chat",
	DisplayName: "Codex chat",
	Logo:        marks.Codex,
	Provider:    harness.Provider{ID: "openai", Name: "ChatGPT", Logo: marks.OpenAI},
	Executable:  harness.Executable{Default: "codex-acp", Env: "ATTN_CODEX_CHAT_EXECUTABLE"},
	SkillDirs:   agentsSkills,
	HTTPTools:   true,
	Models:      true,
	Efforts:     true,
	Login:       &Login{Of: "codex", Executable: harness.Executable{Default: "codex", Env: "ATTN_CODEX_EXECUTABLE"}, Args: []string{"login", "--device-auth"}},
}

// Agy is Antigravity's agy, which speaks ACP itself.
var Agy = Definition{
	ID:               "agy",
	DisplayName:      "agy",
	Logo:             marks.Antigravity,
	Provider:         harness.Provider{ID: "agy", Name: "Antigravity", Logo: marks.Antigravity},
	Executable:       harness.Executable{Default: "agy", Env: "ATTN_AGY_EXECUTABLE"},
	Args:             []string{"acp"},
	SkillDirs:        agentsSkills,
	HTTPTools:        true,
	InstructionsMeta: []string{"antigravity", "systemPrompt", "append"},
	Models:           true,
	Efforts:          true,
}

// OpenCode is OpenCode, which speaks ACP itself.
var OpenCode = Definition{
	ID:          "opencode",
	DisplayName: "OpenCode",
	Executable:  harness.Executable{Default: "opencode", Env: "ATTN_OPENCODE_EXECUTABLE"},
	Args:        []string{"acp"},
	SkillDirs:   agentsSkills,
	HTTPTools:   true,
	Models:      true,
	Login:       &Login{Args: []string{"auth", "login"}},
}

// Pi is the pi coding agent, through pi-acp: pi itself speaks only its own RPC.
var Pi = Definition{
	ID:          "pi",
	DisplayName: "Pi",
	Executable:  harness.Executable{Default: "pi-acp", Env: "ATTN_PI_EXECUTABLE"},
	SkillDirs:   agentsSkills,
}

// Definitions are the harness commands attn ships.
var Definitions = []Definition{ClaudeChat, CodexChat, Agy, OpenCode, Pi}

func (def Definition) Facts() harness.Facts {
	return harness.Facts{
		ID:                    def.ID,
		DisplayName:           def.DisplayName,
		Logo:                  def.Logo,
		Provider:              def.Provider,
		Options:               harness.Options{InitialPrompt: true, ModelPin: def.Models, EffortPin: def.Efforts},
		ModelDiscovery:        def.Models,
		Executable:            def.Executable,
		SkillDirs:             def.SkillDirs,
		Signals:               harness.Signals{StateAuthority: harness.StateByHarness},
		Recovery:              harness.ByServer,
		Activity:              true,
		ConversationIsSession: true,
		AgentTools:            def.HTTPTools,
		Chat:                  true,
	}
}
