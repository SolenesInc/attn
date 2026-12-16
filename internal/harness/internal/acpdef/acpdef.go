// Package acpdef holds the harness commands attn runs as attn chats over ACP, as data (D2).
package acpdef

import (
	"path/filepath"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/harness/internal/marks"
)

// Definition is one harness command attn runs as an attn chat over ACP: data, never code (D2).
type Definition struct {
	// Harness is who the definition's harness is; the definition becomes its chat adapter.
	Harness    harness.Harness
	Executable harness.Executable
	Args       []string
	Env        []string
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
	// StartupMeta is the _meta path under which the agent's answer to session/new carries a notice about itself that it
	// also sends as an agent message outside any prompt, which a chat does not show: pi-acp 0.0.36 sends pi's version and
	// any update it offers as piAcp.startupInfo.
	StartupMeta []string
	// Models: the agent offers a session config option of category model, so a chat picks its model.
	Models bool
	// Efforts is how the probe learns the efforts the agent offers on each model, under thought_level; NoEfforts for an
	// agent with no thought_level, as OpenCode 2.4.5.
	Efforts EffortSource
	// Login is the agent's own sign-in for an agent whose initialize lists no auth method of type terminal, as
	// codex-acp 2.13.0 and OpenCode 2.4.5 list none.
	Login *Terminal
	// Logout is the agent's own sign-out; agy 1.5.27 and pi-acp 0.0.36 have none.
	Logout *Terminal
	// SignInStatus: the agent says who is signed in by auth/status_update, around its answer to session/new.
	SignInStatus bool
	// SignInUnconfirmed: the agent opens a session signed out and never says whether it is signed in, as OpenCode
	// 2.4.5 does, so attn offers its sign-in beside its models.
	SignInUnconfirmed bool
	// Download is the agent attn downloads into its own folder for a machine with no other, as Executable.Own.
	Download *Download
	// UpdatesItself: the agent replaces its own program with a newer one as it runs, as agy does, so attn never
	// downloads its pinned version over it.
	UpdatesItself bool
}

// EffortSource is how the probe learns each model's efforts.
type EffortSource uint8

const (
	NoEfforts EffortSource = iota
	// EffortsBySwitching: the probe sets its session to each listed model in turn and reads thought_level from each
	// answer, as codex-acp 2.13.0, pi-acp 0.0.36 and agy 1.5.24 offer only the current model's efforts there.
	EffortsBySwitching
	// EffortsInAirMeta: the probe declares JetBrains' AIR in initialize and reads each model option's
	// _meta.jetbrains.air.reasoningEfforts, as claude-agent-acp 0.115.1 states them, where 16 switches took 10.9 s.
	EffortsInAirMeta
)

// Download is an agent's archive for each platform attn downloads it on, keyed as "linux-amd64" or "darwin-arm64", with
// the digest attn checks it against, or the npm packages attn installs with their own integrity hashes and no install
// scripts.
type Download struct {
	Version  string             `json:"version"`
	Archives map[string]Archive `json:"archives,omitempty"`
	NPM      []string           `json:"npm,omitempty"`
}

// Archive is one download: its address and its "sha256:<hex>" or "sha512:<hex>" digest.
type Archive struct {
	URL    string `json:"url"`
	Digest string `json:"digest"`
}

// Terminal is a command attn runs in a terminal with Args: the program the harness runs in a terminal when OfTerminal,
// as Codex in a chat signs in with Codex's own login, else Beside, the program beside the agent's own download, or
// the agent's own executable when neither names one.
type Terminal struct {
	OfTerminal bool
	Beside     string
	Args       []string
}

// ClaudeCode is Claude Code in a chat, through Zed's claude-agent-acp.
var ClaudeCode = Definition{
	Harness:         claude.Harness(),
	Executable:      harness.Executable{Default: "claude-agent-acp", Env: "ATTN_CLAUDE_CHAT_EXECUTABLE", Own: "claude-agent-acp"},
	Download:        &claudeAgentACP,
	OwnWork:         true,
	HTTPTools:       true,
	MarksBackground: true,
	Models:          true,
	Efforts:         EffortsInAirMeta,
	SignInStatus:    true,
	Logout:          &Terminal{Args: []string{"--cli", "auth", "logout"}},
}

// agentsSkills is the folder of Agent Skills that codex-acp, agy 1.5.24, OpenCode 2.4.5 and pi 1.3.0 all read.
func agentsSkills(_ func(string) string, homeDir string) ([]string, error) {
	return []string{filepath.Join(homeDir, ".agents", "skills")}, nil
}

// Codex is Codex in a chat, through codex-acp, which runs a Codex app server of its own.
var Codex = Definition{
	Harness:    codex.Harness(),
	Executable: harness.Executable{Default: "codex-acp", Env: "ATTN_CODEX_CHAT_EXECUTABLE", Own: "node_modules/.bin/codex-acp"},
	Download:   &codexACP,
	HTTPTools:  true,
	Models:     true,
	Efforts:    EffortsBySwitching,
	Login:      &Terminal{OfTerminal: true, Beside: "codex", Args: []string{"login", "--device-auth"}},
	Logout:     &Terminal{OfTerminal: true, Beside: "codex", Args: []string{"logout"}},
}

// Agy is Antigravity's agy, which speaks ACP itself.
var Agy = Definition{
	Harness: harness.Harness{
		ID:          "agy",
		DisplayName: "agy",
		Logo:        marks.Antigravity,
		Provider:    harness.Provider{ID: "agy", Name: "Antigravity", Logo: marks.Antigravity},
		SkillDirs:   agentsSkills,
	},
	Executable:       harness.Executable{Default: "agy", Env: "ATTN_AGY_CHAT_EXECUTABLE", Own: "antigravity"},
	Download:         &antigravityCLI,
	Args:             []string{"acp"},
	HTTPTools:        true,
	InstructionsMeta: []string{"antigravity", "systemPrompt", "append"},
	Models:           true,
	Efforts:          EffortsBySwitching,
	UpdatesItself:    true,
}

// OpenCode is OpenCode, which speaks ACP itself.
var OpenCode = Definition{
	Harness:           harness.Harness{ID: "opencode", DisplayName: "OpenCode", SkillDirs: agentsSkills},
	Executable:        harness.Executable{Default: "opencode", Env: "ATTN_OPENCODE_CHAT_EXECUTABLE", Own: "opencode"},
	Download:          &openCode,
	Args:              []string{"acp"},
	HTTPTools:         true,
	Models:            true,
	Login:             &Terminal{Args: []string{"auth", "login"}},
	Logout:            &Terminal{Args: []string{"auth", "logout"}},
	SignInUnconfirmed: true,
}

// Pi is the pi coding agent, through pi-acp: pi itself speaks only its own RPC.
var Pi = Definition{
	Harness:     harness.Harness{ID: "pi", DisplayName: "Pi", SkillDirs: agentsSkills},
	Executable:  harness.Executable{Default: "pi-acp", Env: "ATTN_PI_CHAT_EXECUTABLE", Own: "node_modules/.bin/pi-acp"},
	Download:    &piACP,
	Models:      true,
	Efforts:     EffortsBySwitching,
	StartupMeta: []string{"piAcp", "startupInfo"},
}

// Definitions are the harness commands attn ships.
var Definitions = []Definition{ClaudeCode, Codex, Agy, OpenCode, Pi}

// ID is the definition's harness.
func (def Definition) ID() harness.ID { return def.Harness.ID }

// Facts are how the chat adapter runs the definition's harness.
func (def Definition) Facts() harness.AdapterFacts {
	return harness.AdapterFacts{
		Options:               harness.Options{InitialPrompt: true, ModelPin: def.Models, EffortPin: def.Efforts != NoEfforts},
		ModelDiscovery:        def.Models,
		Executable:            def.Executable,
		Signals:               harness.Signals{StateAuthority: harness.StateByHarness},
		Recovery:              harness.ByServer,
		Activity:              true,
		ConversationIsSession: true,
		AgentTools:            def.HTTPTools,
	}
}

// claudeAgentACP is the ACP registry's claude-acp 0.115.1, whose archive also holds the Claude Code it runs.
var claudeAgentACP = Download{Version: "0.115.1", Archives: map[string]Archive{
	"darwin-arm64": {URL: "https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v0.115.1/claude-agent-acp-darwin-arm64.zip", Digest: "sha256:7f2e4e0ab0a6aebccf1a1cf361b32ebc57a98c9f5098e2966beedebca55451b1"},
	"darwin-amd64": {URL: "https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v0.115.1/claude-agent-acp-darwin-x64.zip", Digest: "sha256:284fd393a93d295890e07daa4264e8a1efb285cad73ba158674fe314f14f8c5e"},
	"linux-amd64":  {URL: "https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v0.115.1/claude-agent-acp-linux-x64.tar.gz", Digest: "sha256:a0b1b4e23c3472643cd0bd82097ec19ff3e83296e46cd09fa46cd8be0a9c2436"},
	"linux-arm64":  {URL: "https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v0.115.1/claude-agent-acp-linux-arm64.tar.gz", Digest: "sha256:d3592c8a45222e90e6e9f906761cbaf8a803b7eab3cc6840017af912c8cfcf77"},
}}

// antigravityCLI is the agy Google's updater named newest on 2026-12-09; agy updates itself in place once it runs.
var antigravityCLI = Download{Version: "1.5.27", Archives: map[string]Archive{
	"linux-amd64":  {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/linux-x64/cli_linux_x64.tar.gz", Digest: "sha512:10e4b681c388e020d56f25e07c1838d5dee2a23a57b2cd36bc354c02a58d212b6cbc3b0b7e713c8acd697ac1e74317abbd60aeebb6351ae21c3a158c7ecef8be"},
	"linux-arm64":  {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/linux-arm/cli_linux_arm64.tar.gz", Digest: "sha512:a3fd0c0844122e9c49471dca97064a34767291243466465be87ade0a258c2f3f36b206b3d0b3c4d281464a8541f56f8675c179952bb258b75d018b95e4d2bf23"},
	"darwin-arm64": {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/darwin-arm/cli_mac_arm64.tar.gz", Digest: "sha512:3a6b3b50c27d2977439518818bfedb18f76df7248be7b0a9fe8cfdc2fd70e1fdd761be1fff08ef58311f9b90484ae80cf169d00a4925ecbdd8307875423b1ff2"},
	"darwin-amd64": {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/darwin-x64/cli_mac_x64.tar.gz", Digest: "sha512:bb9490c4279769d4e5a0c9e8719ef16e77a40815bc42f5ea5a7f67c6b93148d39c8e8ced5faacdd225532967f7b42bf6363dd525b9974a443bd0d30f5e75289a"},
}}

// openCode is OpenCode 2.4.5, with the digests its GitHub release gives.
var openCode = Download{Version: "2.4.5", Archives: map[string]Archive{
	"darwin-arm64": {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-arm64.zip", Digest: "sha256:97077ee772f5ec5f6a5ab9c8365b1022c3fe83368f4aec83d38eb544dfb3400e"},
	"darwin-amd64": {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-x64.zip", Digest: "sha256:22dd67fc7d02acae1e9d0a3241fc39212aad43357bfee97bd2344f8da2bf1c86"},
	"linux-amd64":  {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-x64.tar.gz", Digest: "sha256:51a439e5522d4dd05c2ac8e97cf3cfddeffdc3d4116f644acb901741d940fdff"},
	"linux-arm64":  {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-arm64.tar.gz", Digest: "sha256:d9728b00903624972871c9c19d5c66a1851f8499d532c93666acf5a465454a5e"},
}}

// codexACP is codex-acp 2.13.0 from npm, with the Codex it runs.
var codexACP = Download{Version: "2.13.0", NPM: []string{"@agentclientprotocol/codex-acp@2.13.0", "@openai/codex@0.172.0"}}

// piACP is pi-acp 0.0.36 from npm, with the pi 1.3.0 it runs.
var piACP = Download{Version: "0.0.36", NPM: []string{"pi-acp@0.0.36", "@earendil-works/pi-coding-agent@1.3.0"}}
