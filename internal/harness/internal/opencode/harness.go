package opencode

import (
	"github.com/victorarias/attn/internal/harness"
)

const (
	executableEnv = "ATTN_OPENCODE_EXECUTABLE"
)

func Facts() harness.AdapterFacts {
	return harness.AdapterFacts{
		Options: harness.Options{
			Resume:                true,
			Yolo:                  true,
			AutoApproveUnreviewed: true,
			InitialPrompt:         true,
			LaunchInstructions:    true,
			ModelPin:              true,
			EffortPin:             true,
			ModelEfforts:          true,
		},
		Executable:     harness.Executable{Default: "opencode", Env: executableEnv},
		ModelDiscovery: true,
		ServerTerminal: serverTerminal,
		Caller:         harness.CallerEnv{Scope: ProfileEnv, Conversation: ConversationEnv},
	}
}
