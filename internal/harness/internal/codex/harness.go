package codex

import (
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/marks"
	"github.com/victorarias/attn/internal/modeltiers"
)

func Harness() harness.Harness {
	return harness.Harness{
		ID:          codexID,
		DisplayName: codexDisplayName,
		Logo:        marks.Codex,
		Provider:    harness.Provider{ID: "openai", Name: "ChatGPT", Logo: marks.OpenAI},
		SkillDirs: func(_ func(string) string, homeDir string) ([]string, error) {
			return []string{filepath.Join(homeDir, ".agents", "skills")}, nil
		},
	}
}

func Facts() harness.AdapterFacts {
	return harness.ApplyCapabilityEnv(codexID, harness.AdapterFacts{
		Options: harness.Options{
			Resume:               true,
			Yolo:                 true,
			AutoApprove:          true,
			AutomationExecutable: false,
			InitialPrompt:        true,
			LaunchInstructions:   true,
			ModelPin:             true,
			EffortPin:            true,
			ContextCap:           true,
			Picker:               true,
		},
		Executable: harness.Executable{Default: codexDefaultExecutable, Env: codexExecutableEnvVar},
		Tiers:      map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "gpt-6-luna", Effort: "low"}, modeltiers.Standard: {Model: "gpt-6.1-terra"}, modeltiers.Deep: {Model: "gpt-6.1-sol"}},
		Signals: harness.Signals{
			TurnStarts:             harness.TurnStartsReported,
			Heartbeat:              500 * time.Millisecond,
			ReviewerDwell:          time.Minute,
			ReportsTools:           true,
			ReportsBackgroundTasks: false,
			ReportsSteps:           false,
			ConfirmsFirstTurn:      true,
			Titles:                 harness.TitlesCodex,
			StopsReadable:          true,
			StopsClassified:        true,
			ForgetsRecoveredClaim:  true,
		},
		ModelDiscovery:        true,
		Activity:              true,
		AgentTools:            true,
		ConversationIsSession: true,
		ServerTerminal:        codexServerTerminal,
		Caller:                harness.CallerEnv{Scope: SharedProfileEnv, Conversation: ThreadEnv},
	})
}
