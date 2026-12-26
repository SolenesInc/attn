package daemon_test

import (
	"os"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/conformance"
	"github.com/victorarias/attn/internal/modeltiers"
)

func TestEveryHarnessAnswersTheContractWithItsFake(t *testing.T) {
	w := prepareWorld(t, fakeagent.Claude, fakeagent.Codex, fakeagent.Agy, fakeagent.OpenCode, fakeagent.Pi, fakeagent.Attnx)
	harnesses := daemon.RegisteredHarnesses(t, w.Socket, "attn-plug", `{
		"agent": "house",
		"display_name": "House",
		"capabilities": {"resume": true, "model_pin": true, "effort_pin": true, "yolo": true, "initial_prompt": true, "launch_instructions": true, "state_reporting": true, "pull_request_reporting": true},
		"skill_dirs": [{"home_env": "HOUSE_HOME", "default_home": ".house"}]
	}`)

	terminalOptions := harness.Options{Resume: true, Yolo: true, AutoApprove: true, AutomationExecutable: true, InitialPrompt: true, LaunchInstructions: true, ModelPin: true, EffortPin: true, ContextCap: true, Picker: true}
	claudeOptions := terminalOptions
	claudeOptions.Advisor = true
	codexOptions := terminalOptions
	codexOptions.AutomationExecutable = false
	home := conformance.Home
	conformance.Run(t, harnesses, []conformance.Row{
		{
			Harness: harness.Harness{ID: "claude", DisplayName: "Claude Code", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg"), Provider: harness.Provider{ID: "claude", Name: "Claude", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg")}}, Kind: harness.Terminal, Facts: harness.AdapterFacts{Options: claudeOptions, Executable: harness.Executable{Default: "claude", Env: "ATTN_CLAUDE_EXECUTABLE"}, Tiers: map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "haiku"}, modeltiers.Standard: {Model: "sonnet"}, modeltiers.Deep: {Model: "opus"}}, CrewModel: "fable", ModelDiscovery: true, Activity: true, AgentTools: true, ToolImages: true, ConversationIsSession: true, ScrollToBottom: "\x1b[1;5F", Signals: harness.Signals{TurnStarts: harness.TurnStartsReported, ReportsTools: true, ReportsBackgroundTasks: true, ReportsSteps: true, Heartbeat: 1500 * time.Millisecond, Titles: harness.TitlesClaude, StopsReadable: true, StopsClassified: true, ForkStart: "fork"}},
			SkillDirs: []string{home + "/.claude/skills"},
			Offered:   true,
			OneShot:   true,
		},
		{
			Harness: harness.Harness{ID: "codex", DisplayName: "Codex", Logo: adapterLogo(t, 24, "../harness/internal/marks/codex.svg"), Provider: harness.Provider{ID: "openai", Name: "ChatGPT", Logo: adapterLogo(t, 411, "../harness/internal/marks/openai.svg")}}, Kind: harness.Terminal, Facts: harness.AdapterFacts{Options: codexOptions, Executable: harness.Executable{Default: "codex", Env: "ATTN_CODEX_EXECUTABLE"}, Tiers: map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "gpt-6-luna", Effort: "low"}, modeltiers.Standard: {Model: "gpt-6.1-terra"}, modeltiers.Deep: {Model: "gpt-6.1-sol"}}, ModelDiscovery: true, Activity: true, AgentTools: true, ConversationIsSession: true, Caller: harness.CallerEnv{Scope: "ATTN_CODEX_SHARED_PROFILE", Conversation: "CODEX_THREAD_ID"}, Signals: harness.Signals{TurnStarts: harness.TurnStartsReported, ReportsTools: true, Heartbeat: 500 * time.Millisecond, ReviewerDwell: time.Minute, ConfirmsFirstTurn: true, Titles: harness.TitlesCodex, StopsReadable: true, StopsClassified: true, ForgetsRecoveredClaim: true}},
			SkillDirs:      []string{home + "/.agents/skills"},
			ServerTerminal: "codex-server-6c1d6ced",
			Offered:        true,
			OneShot:        true,
		},
		{
			Harness: harness.Harness{ID: "claude", DisplayName: "Claude Code", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg"), Provider: harness.Provider{ID: "claude", Name: "Claude", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg")}}, Kind: harness.Chat, Facts: harness.AdapterFacts{Options: harness.Options{Yolo: true, InitialPrompt: true, ModelPin: true, EffortPin: true}, Executable: harness.Executable{Default: "claude", Env: "ATTN_CLAUDE_CHAT_EXECUTABLE"}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true},
			SkillDirs: []string{home + "/.claude/skills"},
			Offered:   true,
		},
		{
			Harness: harness.Harness{ID: "codex", DisplayName: "Codex", Logo: adapterLogo(t, 24, "../harness/internal/marks/codex.svg"), Provider: harness.Provider{ID: "openai", Name: "ChatGPT", Logo: adapterLogo(t, 411, "../harness/internal/marks/openai.svg")}}, Kind: harness.Chat, Facts: harness.AdapterFacts{Options: harness.Options{Yolo: true, InitialPrompt: true, ModelPin: true, EffortPin: true}, Executable: harness.Executable{Default: "codex-acp", Env: "ATTN_CODEX_CHAT_EXECUTABLE", Own: "node_modules/.bin/codex-acp"}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Harness: harness.Harness{ID: "agy", DisplayName: "agy", Logo: adapterLogo(t, 24, "../harness/internal/marks/antigravity.svg"), Provider: harness.Provider{ID: "agy", Name: "Antigravity", Logo: adapterLogo(t, 24, "../harness/internal/marks/antigravity.svg")}}, Kind: harness.Chat, Facts: harness.AdapterFacts{Executable: harness.Executable{Default: "agy", Env: "ATTN_AGY_CHAT_EXECUTABLE", Own: "antigravity"}, Options: harness.Options{Yolo: true, InitialPrompt: true, ModelPin: true, EffortPin: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Harness: harness.Harness{ID: "opencode", DisplayName: "OpenCode"}, Kind: harness.Terminal, Facts: harness.AdapterFacts{Options: harness.Options{Resume: true, Yolo: true, AutoApproveUnreviewed: true, InitialPrompt: true, LaunchInstructions: true, ModelPin: true, EffortPin: true, ModelEfforts: true}, Executable: harness.Executable{Default: "opencode", Env: "ATTN_OPENCODE_EXECUTABLE"}, ModelDiscovery: true, Caller: harness.CallerEnv{Scope: "ATTN_OPENCODE_PROFILE", Conversation: "OPENCODE_SESSION_ID"}},
			SkillDirs:      []string{home + "/.agents/skills"},
			ServerTerminal: "opencode-server-6c1d6ced",
			OneShot:        true,
			Offered:        true,
		},
		{
			Harness: harness.Harness{ID: "opencode", DisplayName: "OpenCode"}, Kind: harness.Chat, Facts: harness.AdapterFacts{Executable: harness.Executable{Default: "opencode", Env: "ATTN_OPENCODE_CHAT_EXECUTABLE", Own: "opencode"}, Options: harness.Options{Yolo: true, InitialPrompt: true, ModelPin: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Harness: harness.Harness{ID: "pi", DisplayName: "Pi"}, Kind: harness.Chat, Facts: harness.AdapterFacts{Executable: harness.Executable{Default: "pi-acp", Env: "ATTN_PI_CHAT_EXECUTABLE", Own: "node_modules/.bin/pi-acp"}, Options: harness.Options{InitialPrompt: true, ModelPin: true, EffortPin: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Harness: harness.Harness{ID: "attnx", DisplayName: "attnx"}, Kind: harness.Chat, Facts: harness.AdapterFacts{Executable: harness.Executable{Default: "attnx", Env: "ATTN_ATTNX_CHAT_EXECUTABLE", Own: "attnx"}, Options: harness.Options{Yolo: true, InitialPrompt: true, ModelPin: true, EffortPin: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Harness: harness.Harness{ID: "house", DisplayName: "House", Owner: "attn-plug"}, Kind: harness.Terminal, Facts: harness.AdapterFacts{Options: harness.Options{Resume: true, Yolo: true, InitialPrompt: true, LaunchInstructions: true, ModelPin: true, EffortPin: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness, ReportsTools: true, Heartbeat: 500 * time.Millisecond, ReviewerDwell: time.Minute, StopsReadable: true, StopsClassified: true}},
			SkillDirs: []string{home + "/.house/skills"},
			Offered:   true,
		},
	})
}

func adapterLogo(t *testing.T, view float64, file string) harness.Logo {
	t.Helper()
	body, err := os.ReadFile(file)
	if err != nil {
		t.Fatal(err)
	}
	return harness.Logo{View: view, Body: string(body)}
}
