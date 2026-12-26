package chatdef

import (
	"cmp"
	"encoding/json"
	"fmt"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/download"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/harness/internal/marks"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

type Definition struct {
	Protocol Protocol
	// ReloadsAtCompaction: a session that takes instructions, has had a turn and is opened again with other ones shows
	// them to the model only once it compacts, as codex-acp 2.13.0 with codex 0.172.0 did.
	ReloadsAtCompaction bool
	// Feature is the setting that offers the harness, besides chat_agents_enabled.
	Feature           *setting.Setting
	Close             *harnesshost.Finish
	Harness           harness.Harness
	Executable        harness.Executable
	Args              []string
	Env               func(settingOf func(*setting.Setting) string, attn *harness.AgentTools) []string
	HTTPTools         bool
	AttnServerInEnv   bool
	MapAtLaunch       bool
	PiCommand         string
	ApprovedPrefix    string
	MCPCaller         string
	SkillPrefix       string
	MarksBackground   bool
	SteersByPrompt    bool
	StopDropsSteers   bool
	InstructionsMeta  []string
	StartupMeta       []string
	Models            bool
	Efforts           EffortSource
	Login             *Terminal
	Logout            *Terminal
	SignInUnconfirmed bool
	Modes             map[protocol.ChatPermissionMode]string
	Download          *Download
	UpdatesItself     bool
	AutoCompact       func(model string, window int64, settingOf func(*setting.Setting) string) int64
}

var permissionModes = []protocol.ChatPermissionMode{protocol.ChatPermissionModeAcceptEdits, protocol.ChatPermissionModeAuto, protocol.ChatPermissionModeYolo}

type Protocol string

const (
	ACP        Protocol = "acp"
	StreamJSON Protocol = "stream-json"
	AttnxServe Protocol = "attnx-serve"
)

type EffortSource uint8

const (
	NoEfforts EffortSource = iota
	// EffortsBySwitching: the probe sets its session to each listed model in turn and reads thought_level from each
	// answer, as codex-acp 2.13.0, pi-acp 0.0.36 and agy 1.5.24 offer only the current model's efforts there.
	EffortsBySwitching
	// EffortsInDiscovery: model discovery reads each model's efforts from one answer, as Claude Code 2.1.353 lists them
	// in supportedEffortLevels of initialize and attnx in efforts of attnx models.
	EffortsInDiscovery
)

type Download struct {
	Version  string             `json:"version"`
	Archives map[string]Archive `json:"archives,omitempty"`
	NPM      []string           `json:"npm,omitempty"`
}

type Archive = download.Archive

type Terminal struct {
	OfTerminal bool
	Beside     string
	Args       []string
}

var ClaudeCode = Definition{
	Protocol:        StreamJSON,
	Harness:         claude.Harness(),
	Executable:      harness.Executable{Default: "claude", Env: "ATTN_CLAUDE_CHAT_EXECUTABLE"},
	HTTPTools:       true,
	ApprovedPrefix:  "mcp__attn__",
	MapAtLaunch:     true,
	MarksBackground: true,
	Models:          true,
	Efforts:         EffortsInDiscovery,
	Modes: map[protocol.ChatPermissionMode]string{
		protocol.ChatPermissionModeAcceptEdits: string(claudesdk.PermissionModeAcceptEdits),
		protocol.ChatPermissionModeAuto:        string(claudesdk.PermissionModeAuto),
		protocol.ChatPermissionModeYolo:        string(claudesdk.PermissionModeBypassPermissions),
	},
	AutoCompact: func(_ string, window int64, _ func(*setting.Setting) string) int64 {
		return window - claudeCompactReserve
	},
}

// claudeCompactReserve: Claude Code 2.1.353 reported its auto-compact point as 967,000 of a 1,000,000 window
// (sdkparity corpus context/get-context-usage, wire.jsonl line 4).
const claudeCompactReserve = 33_000

// Codex reports 95% of a model's window as the window and compacts at 90% of the model's window
// (codex protocol/src/openai_models.rs, effective_context_window_percent). With background compaction on,
// attn asks Codex for async_compaction at 85% of the resolved window (codex core/src/session/async_compaction.rs;
// default 65% in features/src/feature_configs.rs, 85% chosen in ask a-gg4vwr).
const (
	codexReportedPercent          = 95
	codexCompactPercent           = 90
	codexBackgroundCompactPercent = 85
)

// OpenCode 2.4.5 keeps the larger of 15% of the window and 16,000 tokens free (core/src/session/compaction.ts).
const (
	openCodeReservePercent = 15
	openCodeReserveFloor   = 16_000
)

// piCompactReserve: pi 1.3.0 compacts 16,384 tokens short of the window (core/settings-defaults.js).
const piCompactReserve = 16_384

// attnx dbaeb7b sums up the older part of a chat before a request of more tokens than these (compactAt in attnx
// models). GPT has a window of 1,050,000 on an API key. On a ChatGPT account it has the window that OpenAI lists for
// that account, and attnx compacts at 90% of it.
const (
	attnxWindowGPTOnKey    = 1_050_000
	attnxCompactGPTOnKey   = 272_000
	attnxCompactGPTPercent = 90
	attnxCompactClaude     = 872_000
	attnxCompactHaiku      = 100_000
)

func attnxCompactAt(model string, window int64) int64 {
	switch {
	case strings.HasPrefix(model, "claude-haiku"):
		return attnxCompactHaiku
	case strings.HasPrefix(model, "claude-"):
		return attnxCompactClaude
	case window == attnxWindowGPTOnKey:
		return attnxCompactGPTOnKey
	}
	return window * attnxCompactGPTPercent / 100
}

func CompactThreshold(id, model string, window int64, settingOf func(*setting.Setting) string) int64 {
	for _, def := range Definitions {
		if string(def.ID()) == id && def.AutoCompact != nil && window > 0 {
			return def.AutoCompact(model, window, settingOf)
		}
	}
	return 0
}

func codexBackgroundCompaction(settingOf func(*setting.Setting) string) bool {
	return settingOf != nil && setting.ParseBool(settingOf(setting.CodexChatBackgroundCompactionEnabled))
}

func (def Definition) ApprovedTools() []string {
	if def.ApprovedPrefix == "" {
		return nil
	}
	return approvedTools(def.ApprovedPrefix)
}

func approvedTools(prefix string) []string {
	named := make([]string, len(harness.ApprovedAgentTools))
	for i, tool := range harness.ApprovedAgentTools {
		named[i] = prefix + tool
	}
	return named
}

func agentsSkills(_ func(string) string, homeDir string) ([]string, error) {
	return []string{filepath.Join(homeDir, ".agents", "skills")}, nil
}

var Codex = Definition{
	Protocol:        ACP,
	Harness:         codex.Harness(),
	Executable:      harness.Executable{Default: "codex-acp", Env: "ATTN_CODEX_CHAT_EXECUTABLE", Own: "node_modules/.bin/codex-acp"},
	Download:        &codexACP,
	HTTPTools:       true,
	AttnServerInEnv: true,
	MapAtLaunch:     true,
	Models:          true,
	Efforts:         EffortsBySwitching,
	Login:           &Terminal{OfTerminal: true, Beside: "codex", Args: []string{"login", "--device-auth"}},
	Logout:          &Terminal{OfTerminal: true, Beside: "codex", Args: []string{"logout"}},
	Modes: map[protocol.ChatPermissionMode]string{
		protocol.ChatPermissionModeAcceptEdits: "workspace-write",
		protocol.ChatPermissionModeAuto:        "agent",
		protocol.ChatPermissionModeYolo:        "workspace-write",
	},
	Env:                 codexEnv,
	SkillPrefix:         "$",
	ReloadsAtCompaction: true,
	AutoCompact: func(_ string, window int64, settingOf func(*setting.Setting) string) int64 {
		percent := int64(codexCompactPercent)
		if codexBackgroundCompaction(settingOf) {
			percent = codexBackgroundCompactPercent
		}
		return window * percent / codexReportedPercent
	},
}

func codexEnv(settingOf func(*setting.Setting) string, attn *harness.AgentTools) []string {
	config := map[string]any{}
	if codexBackgroundCompaction(settingOf) {
		config["features"] = map[string]any{"async_compaction": map[string]any{"enabled": true, "model_async_compact_threshold_percent": codexBackgroundCompactPercent}}
		config["suppress_unstable_features_warning"] = true
	}
	if attn != nil {
		for _, s := range codex.CodexAgentToolServer(attn.URL, codex.CodexSetting{Key: "bearer_token_env_var", Value: harness.AgentCredentialEnv}) {
			config[s.Key] = s.Value
		}
	}
	if len(config) == 0 {
		return nil
	}
	raw, _ := json.Marshal(config)
	return []string{"CODEX_CONFIG=" + string(raw)}
}

// Agy steers by a second session/prompt: agy 1.5.25 ended the first with end_turn at once and answered the second when
// the whole turn ended, in 4 of 4 live runs.
var Agy = Definition{
	Protocol: ACP,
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
	MapAtLaunch:      true,
	ApprovedPrefix:   "mcp_attn_",
	MCPCaller:        "call_mcp_tool",
	SteersByPrompt:   true,
	InstructionsMeta: []string{"antigravity", "systemPrompt", "append"},
	Models:           true,
	Efforts:          EffortsBySwitching,
	Modes: map[protocol.ChatPermissionMode]string{
		protocol.ChatPermissionModeAcceptEdits: "accept-edits",
		protocol.ChatPermissionModeAuto:        "auto",
		protocol.ChatPermissionModeYolo:        "accept-edits",
	},
	UpdatesItself: true,
}

// openCodeAsks lets an OpenCode agent edit files alone and makes it ask before its other calls. The .env patterns are
// OpenCode's defaults, which an agent's own rules replace. OpenCode takes the last rule that matches a call.
func openCodeAsks() string {
	return `"*":"ask","read":{"*":"allow","*.env":"ask","*.env.*":"ask","*.env.example":"allow"},"edit":"allow","list":"allow","glob":"allow","grep":"allow","skill":"allow","todowrite":"allow","todoread":"allow"` + openCodeAllows(approvedTools("attn_"))
}

func openCodeAllows(tools []string) string {
	var rules strings.Builder
	for _, tool := range tools {
		fmt.Fprintf(&rules, `,%q:"allow"`, tool)
	}
	return rules.String()
}

// openCodeAgents adds the agent of Accept edits, as OpenCode's own build agent asks about no command, and the one
// subagent it may start, as OpenCode's own subagents ask about none either.
func openCodeAgents() string {
	asks := openCodeAsks()
	return `{"agent":{"accept-edits":{"mode":"primary","description":"Edits files alone and asks before its other calls.","permission":{` + asks + `,"subagent":{"*":"deny","accept-edits-helper":"allow"}}},"accept-edits-helper":{"mode":"subagent","description":"General-purpose agent for research and tasks of several steps.","permission":{` + asks + `,"subagent":"deny"}}}}`
}

var OpenCode = Definition{
	Protocol:          ACP,
	Harness:           harness.Harness{ID: "opencode", DisplayName: "OpenCode", SkillDirs: agentsSkills},
	Executable:        harness.Executable{Default: "opencode", Env: "ATTN_OPENCODE_CHAT_EXECUTABLE", Own: "opencode"},
	Download:          &openCode,
	Args:              []string{"acp"},
	HTTPTools:         true,
	Models:            true,
	Login:             &Terminal{Args: []string{"auth", "login"}},
	Logout:            &Terminal{Args: []string{"auth", "logout"}},
	SignInUnconfirmed: true,
	Env: func(func(*setting.Setting) string, *harness.AgentTools) []string {
		return []string{"OPENCODE_CONFIG_CONTENT=" + openCodeAgents()}
	},
	Modes: map[protocol.ChatPermissionMode]string{
		protocol.ChatPermissionModeAcceptEdits: "accept-edits",
		protocol.ChatPermissionModeYolo:        "build",
	},
	AutoCompact: func(_ string, window int64, _ func(*setting.Setting) string) int64 {
		return window - max(window*openCodeReservePercent/100, openCodeReserveFloor)
	},
}

var Pi = Definition{
	Protocol:        ACP,
	Harness:         harness.Harness{ID: "pi", DisplayName: "Pi", SkillDirs: agentsSkills},
	Executable:      harness.Executable{Default: "pi-acp", Env: "ATTN_PI_CHAT_EXECUTABLE", Own: "node_modules/.bin/pi-acp"},
	Download:        &piACP,
	HTTPTools:       true,
	AttnServerInEnv: true,
	MapAtLaunch:     true,
	PiCommand:       "pi",
	SkillPrefix:     "skill:",
	Models:          true,
	Efforts:         EffortsBySwitching,
	StartupMeta:     []string{"piAcp", "startupInfo"},
	StopDropsSteers: true,
	Modes:           map[protocol.ChatPermissionMode]string{protocol.ChatPermissionModeYolo: ""},
	AutoCompact:     func(_ string, window int64, _ func(*setting.Setting) string) int64 { return window - piCompactReserve },
}

// Attnx's modes say which tools attnx serve runs without asking: the ones for files, or every one.
var Attnx = Definition{
	Protocol:        AttnxServe,
	Feature:         setting.AttnxChatEnabled,
	Harness:         harness.Harness{ID: "attnx", DisplayName: "attnx", SkillDirs: agentsSkills},
	Executable:      harness.Executable{Default: "attnx", Env: "ATTN_ATTNX_CHAT_EXECUTABLE", Own: "attnx"},
	HTTPTools:       true,
	MapAtLaunch:     true,
	ApprovedPrefix:  "mcp__attn__",
	MarksBackground: true,
	Models:          true,
	Efforts:         EffortsInDiscovery,
	Modes: map[protocol.ChatPermissionMode]string{
		protocol.ChatPermissionModeAcceptEdits: "files",
		protocol.ChatPermissionModeYolo:        "*",
	},
	AutoCompact: func(model string, window int64, _ func(*setting.Setting) string) int64 {
		return min(window, attnxCompactAt(model, window))
	},
}

var Definitions = []Definition{ClaudeCode, Codex, Agy, OpenCode, Pi, Attnx}

func Of(id harness.ID) (Definition, bool) {
	for _, def := range Definitions {
		if def.ID() == id {
			return def, true
		}
	}
	return Definition{}, false
}

func (def Definition) ID() harness.ID { return def.Harness.ID }

func (def Definition) CommandKind(name string) protocol.ChatSlashCommandKind {
	switch {
	case def.SkillPrefix == "":
		return ""
	case strings.HasPrefix(name, def.SkillPrefix):
		return protocol.ChatSlashCommandKindSkill
	}
	return protocol.ChatSlashCommandKindCommand
}

func (def Definition) ProviderID() string {
	return cmp.Or(def.Harness.Provider.ID, string(def.ID()))
}

func (def Definition) PermissionModes() []protocol.ChatPermissionMode {
	return slices.DeleteFunc(slices.Clone(permissionModes), func(m protocol.ChatPermissionMode) bool {
		_, has := def.Modes[m]
		return !has
	})
}

// PermissionMode is the mode a chat uses under this harness: the picked one, YOLO when none is picked, or else the
// harness's most careful one.
func (def Definition) PermissionMode(picked protocol.ChatPermissionMode) protocol.ChatPermissionMode {
	if picked == "" {
		return protocol.ChatPermissionModeYolo
	}
	if _, has := def.Modes[picked]; has {
		return picked
	}
	return def.PermissionModes()[0]
}

func (def Definition) ExtraEnv(settingOf func(*setting.Setting) string, attn *harness.AgentTools) []string {
	if def.Env == nil {
		return nil
	}
	return def.Env(settingOf, attn)
}

func (def Definition) Facts() harness.AdapterFacts {
	modes := def.PermissionModes()
	return harness.AdapterFacts{
		Options:               harness.Options{Yolo: len(modes) > 1 && slices.Contains(modes, protocol.ChatPermissionModeYolo), InitialPrompt: true, ModelPin: def.Models, EffortPin: def.Efforts != NoEfforts},
		ModelDiscovery:        def.Models,
		Executable:            def.Executable,
		Signals:               harness.Signals{StateAuthority: harness.StateByHarness},
		Recovery:              harness.ByServer,
		Activity:              true,
		ConversationIsSession: true,
		AgentTools:            def.HTTPTools,
	}
}

// antigravityCLI is the agy Google's updater named newest on 2026-12-09; agy updates itself in place once it runs.
var antigravityCLI = Download{Version: "1.5.27", Archives: map[string]Archive{
	"linux-amd64":  {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/linux-x64/cli_linux_x64.tar.gz", Digest: "sha512:10e4b681c388e020d56f25e07c1838d5dee2a23a57b2cd36bc354c02a58d212b6cbc3b0b7e713c8acd697ac1e74317abbd60aeebb6351ae21c3a158c7ecef8be"},
	"linux-arm64":  {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/linux-arm/cli_linux_arm64.tar.gz", Digest: "sha512:a3fd0c0844122e9c49471dca97064a34767291243466465be87ade0a258c2f3f36b206b3d0b3c4d281464a8541f56f8675c179952bb258b75d018b95e4d2bf23"},
	"darwin-arm64": {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/darwin-arm/cli_mac_arm64.tar.gz", Digest: "sha512:3a6b3b50c27d2977439518818bfedb18f76df7248be7b0a9fe8cfdc2fd70e1fdd761be1fff08ef58311f9b90484ae80cf169d00a4925ecbdd8307875423b1ff2"},
	"darwin-amd64": {URL: "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/darwin-x64/cli_mac_x64.tar.gz", Digest: "sha512:bb9490c4279769d4e5a0c9e8719ef16e77a40815bc42f5ea5a7f67c6b93148d39c8e8ced5faacdd225532967f7b42bf6363dd525b9974a443bd0d30f5e75289a"},
}}

var openCode = Download{Version: "2.4.5", Archives: map[string]Archive{
	"darwin-arm64": {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-arm64.zip", Digest: "sha256:97077ee772f5ec5f6a5ab9c8365b1022c3fe83368f4aec83d38eb544dfb3400e"},
	"darwin-amd64": {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-x64.zip", Digest: "sha256:22dd67fc7d02acae1e9d0a3241fc39212aad43357bfee97bd2344f8da2bf1c86"},
	"linux-amd64":  {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-x64.tar.gz", Digest: "sha256:51a439e5522d4dd05c2ac8e97cf3cfddeffdc3d4116f644acb901741d940fdff"},
	"linux-arm64":  {URL: "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-arm64.tar.gz", Digest: "sha256:d9728b00903624972871c9c19d5c66a1851f8499d532c93666acf5a465454a5e"},
}}

var codexACP = Download{Version: "2.13.0", NPM: []string{"@agentclientprotocol/codex-acp@2.13.0", "@openai/codex@0.172.0"}}

var piACP = Download{Version: "0.0.36", NPM: []string{"pi-acp@0.0.36", "@earendil-works/pi-coding-agent@1.3.0"}}
