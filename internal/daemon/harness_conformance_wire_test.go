package daemon_test

import (
	"os"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/conformance"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestEveryHarnessAnswersTheContractWithItsFake(t *testing.T) {
	t.Setenv(fakeagent.PlugAgentEnv, "house")
	t.Setenv("ATTN_FAKE_PLUG_DISPLAY_NAME", "House")
	t.Setenv(fakeagent.PlugCapabilitiesEnv, "resume,model_pin,effort_pin,yolo,launch_instructions,state_reporting,pull_request_reporting")
	t.Setenv(fakeagent.PlugSkillDirsEnv, `[{"home_env":"HOUSE_HOME","default_home":".house"}]`)
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex, fakeagent.Sigma, fakeagent.Plug, fakeagent.ClaudeChat, fakeagent.CodexChat, fakeagent.Agy, fakeagent.OpenCode, fakeagent.Pi)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	setSetting(t, app, "chat_agents_enabled", "true")
	testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
		for _, id := range []string{"claude", "codex", "sigma", "house", "claude-chat", "codex-chat", "agy", "opencode", "pi"} {
			h, ok := testworld.FindHarness(m.Harnesses, id)
			if !ok || !h.Offered || h.Installation != protocol.HarnessInstallationInstalled {
				return false
			}
		}
		return true
	})

	terminalOptions := harness.Options{Resume: true, Yolo: true, AutoApprove: true, AutomationExecutable: true, InitialPrompt: true, LaunchInstructions: true, ModelPin: true, EffortPin: true, ContextCap: true, Picker: true}
	claudeOptions := terminalOptions
	claudeOptions.Advisor = true
	codexOptions := terminalOptions
	codexOptions.AutomationExecutable = false
	sigmaOptions := harness.Options{Resume: true, Yolo: true, AutoApprove: true, AutoApproveUnreviewed: true, InitialPrompt: true, LaunchInstructions: true, ModelPin: true, EffortPin: true}
	home := conformance.Home
	conformance.Run(t, w.daemon.Harnesses(), []conformance.Row{
		{
			Facts: harness.Facts{ID: "claude", DisplayName: "Claude Code", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg"), Provider: harness.Provider{ID: "claude", Name: "Claude", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg")}, Options: claudeOptions, Executable: harness.Executable{Default: "claude", Env: "ATTN_CLAUDE_EXECUTABLE"}, Tiers: map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "haiku"}, modeltiers.Standard: {Model: "sonnet"}, modeltiers.Deep: {Model: "opus"}}, CrewModel: "fable", ModelDiscovery: true, Activity: true, AgentTools: true, ToolImages: true, ConversationIsSession: true, ScrollToBottom: "\x1b[1;5F",
				Signals: harness.Signals{TurnStarts: harness.TurnStartsReported, ReportsTools: true, ReportsBackgroundTasks: true, ReportsSteps: true, Heartbeat: 1500 * time.Millisecond, Titles: harness.TitlesClaude, StopsReadable: true, StopsClassified: true, ForkStart: "fork"}},
			SkillDirs: []string{home + "/.claude/skills"},
			Offered:   true,
			OneShot:   true,
		},
		{
			Facts: harness.Facts{ID: "codex", DisplayName: "Codex", Logo: adapterLogo(t, 24, "../harness/internal/marks/codex.svg"), Provider: harness.Provider{ID: "openai", Name: "ChatGPT", Logo: adapterLogo(t, 411, "../harness/internal/marks/openai.svg")}, Options: codexOptions, Executable: harness.Executable{Default: "codex", Env: "ATTN_CODEX_EXECUTABLE"}, Tiers: map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "gpt-6-luna", Effort: "low"}, modeltiers.Standard: {Model: "gpt-6.1-terra"}, modeltiers.Deep: {Model: "gpt-6.1-sol"}}, ModelDiscovery: true, Activity: true, AgentTools: true, ConversationIsSession: true,
				Caller:  harness.CallerEnv{Scope: "ATTN_CODEX_SHARED_PROFILE", Conversation: "CODEX_THREAD_ID"},
				Signals: harness.Signals{TurnStarts: harness.TurnStartsReported, ReportsTools: true, Heartbeat: 500 * time.Millisecond, ReviewerDwell: time.Minute, ConfirmsFirstTurn: true, Titles: harness.TitlesCodex, StopsReadable: true, StopsClassified: true, ForgetsRecoveredClaim: true}},
			SkillDirs:      []string{home + "/.agents/skills"},
			ServerTerminal: "codex-server-6c1d6ced",
			Offered:        true,
			OneShot:        true,
		},
		{
			Facts:          harness.Facts{ID: "sigma", DisplayName: "Sigma", Logo: adapterLogo(t, 24, "../harness/internal/sigma/logo.svg"), ProviderLogos: map[string]harness.Logo{"claude": adapterLogo(t, 257, "../harness/internal/marks/claude.svg"), "openai": adapterLogo(t, 411, "../harness/internal/marks/openai.svg"), "agy": adapterLogo(t, 24, "../harness/internal/marks/antigravity.svg")}, Options: sigmaOptions, Executable: harness.Executable{Default: "sigma", Env: "ATTN_SIGMA_EXECUTABLE"}, Signals: harness.Signals{Heartbeat: 500 * time.Millisecond}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ToolImages: true, ConversationIsSession: true, Chat: true},
			SkillDirs:      []string{home + "/.sigma/skills", home + "/.claude/skills"},
			ServerTerminal: "sigma-server",
			Offered:        true,
			OneShot:        true,
		},
		{
			Facts:     harness.Facts{ID: "claude-chat", DisplayName: "Claude", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg"), Provider: harness.Provider{ID: "claude", Name: "Claude", Logo: adapterLogo(t, 257, "../harness/internal/marks/claude.svg")}, Options: harness.Options{InitialPrompt: true, ModelPin: true, EffortPin: true}, Executable: harness.Executable{Default: "claude-agent-acp", Env: "ATTN_CLAUDE_CHAT_EXECUTABLE", Own: "claude-agent-acp"}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true, Chat: true},
			SkillDirs: []string{home + "/.claude/skills"},
			Offered:   true,
		},
		{
			Facts:     harness.Facts{ID: "codex-chat", DisplayName: "Codex chat", Logo: adapterLogo(t, 24, "../harness/internal/marks/codex.svg"), Provider: harness.Provider{ID: "openai", Name: "ChatGPT", Logo: adapterLogo(t, 411, "../harness/internal/marks/openai.svg")}, Options: harness.Options{InitialPrompt: true, ModelPin: true, EffortPin: true}, Executable: harness.Executable{Default: "codex-acp", Env: "ATTN_CODEX_CHAT_EXECUTABLE", Own: "node_modules/.bin/codex-acp"}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true, Chat: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Facts:     harness.Facts{ID: "agy", DisplayName: "agy", Logo: adapterLogo(t, 24, "../harness/internal/marks/antigravity.svg"), Provider: harness.Provider{ID: "agy", Name: "Antigravity", Logo: adapterLogo(t, 24, "../harness/internal/marks/antigravity.svg")}, Executable: harness.Executable{Default: "agy", Env: "ATTN_AGY_EXECUTABLE", Own: "antigravity"}, Options: harness.Options{InitialPrompt: true, ModelPin: true, EffortPin: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true, Chat: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Facts:     harness.Facts{ID: "opencode", DisplayName: "OpenCode", Executable: harness.Executable{Default: "opencode", Env: "ATTN_OPENCODE_EXECUTABLE", Own: "opencode"}, Options: harness.Options{InitialPrompt: true, ModelPin: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, ModelDiscovery: true, Activity: true, ConversationIsSession: true, AgentTools: true, Chat: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Facts:     harness.Facts{ID: "pi", DisplayName: "Pi", Executable: harness.Executable{Default: "pi-acp", Env: "ATTN_PI_EXECUTABLE", Own: "node_modules/.bin/pi-acp"}, Options: harness.Options{InitialPrompt: true}, Signals: harness.Signals{StateAuthority: harness.StateByHarness}, Recovery: harness.ByServer, Activity: true, ConversationIsSession: true, Chat: true},
			SkillDirs: []string{home + "/.agents/skills"},
			Offered:   true,
		},
		{
			Facts: harness.Facts{ID: "house", DisplayName: "House", Options: harness.Options{Resume: true, Yolo: true, InitialPrompt: true, LaunchInstructions: true, ModelPin: true, EffortPin: true},
				Signals: harness.Signals{StateAuthority: harness.StateByHarness, ReportsTools: true, Heartbeat: 500 * time.Millisecond, ReviewerDwell: time.Minute, StopsReadable: true, StopsClassified: true}, Owner: "attn-plug"},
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
