package claude

import (
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/marks"
	"github.com/victorarias/attn/internal/modeltiers"
)

// Claude Code 2.1.332 binds ctrl+End to scroll:bottom. Its wheel scroll speeds up with the events' timing and drops the first event after a turn, so equal wheel-downs left it 9 to 28 lines short in 3 of 3 runs on an Android phone.
const claudeScrollToBottom = "\x1b[1;5F"

func Harness() harness.Harness {
	return harness.Harness{
		ID:          claudeID,
		DisplayName: claudeDisplayName,
		Logo:        marks.Claude,
		Provider:    harness.Provider{ID: "claude", Name: "Claude", Logo: marks.Claude},
		SkillDirs: func(_ func(string) string, homeDir string) ([]string, error) {
			return []string{filepath.Join(homeDir, ".claude", "skills")}, nil
		},
	}
}

func Facts() harness.AdapterFacts {
	return harness.ApplyCapabilityEnv(claudeID, harness.AdapterFacts{
		Options: harness.Options{
			Resume:               true,
			Yolo:                 true,
			AutoApprove:          true,
			AutomationExecutable: true,
			InitialPrompt:        true,
			LaunchInstructions:   true,
			ModelPin:             true,
			EffortPin:            true,
			ContextCap:           true,
			Picker:               true,
			Advisor:              true,
		},
		Executable: harness.Executable{Default: claudeDefaultExecutable, Env: claudeExecutableEnvVar},
		Tiers:      map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "claude-haiku-5-5"}, modeltiers.Standard: {Model: "claude-sonnet-5-6"}, modeltiers.Deep: {Model: "claude-opus-5-6"}},
		CrewModel:  "claude-fable-5-2",
		Signals: harness.Signals{
			TurnStarts:             harness.TurnStartsReported,
			Heartbeat:              1500 * time.Millisecond,
			ReportsTools:           true,
			ReportsBackgroundTasks: true,
			ReportsSteps:           true,
			Titles:                 harness.TitlesClaude,
			StopsReadable:          true,
			StopsClassified:        true,
			ForkStart:              "fork",
		},
		ModelDiscovery:        true,
		Activity:              true,
		AgentTools:            true,
		ToolImages:            true,
		ConversationIsSession: true,
		ScrollToBottom:        claudeScrollToBottom,
	})
}
