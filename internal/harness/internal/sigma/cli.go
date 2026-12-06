package sigma

import (
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/appserver"
	"github.com/victorarias/attn/internal/harness/internal/marks"
)

const (
	displayName       = "Sigma"
	defaultExecutable = "sigma"
	executableEnvVar  = "ATTN_SIGMA_EXECUTABLE"
)

func Facts() harness.Facts {
	return harness.ApplyCapabilityEnv(harness.Facts{
		ID:          id,
		DisplayName: displayName,
		Logo:        harness.Logo{View: 24, Body: logo},
		ProviderLogos: map[string]harness.Logo{
			"claude": marks.Claude,
			"openai": marks.OpenAI,
			"agy":    marks.Antigravity,
		},
		Options: harness.Options{
			Resume:                true,
			Yolo:                  true,
			AutoApprove:           true,
			AutoApproveUnreviewed: true,
			InitialPrompt:         true,
			LaunchInstructions:    true,
			ModelPin:              true,
			EffortPin:             true,
		},
		Executable:            harness.Executable{Default: defaultExecutable, Env: executableEnvVar},
		SkillDirs:             skillDirs,
		Signals:               harness.Signals{Heartbeat: 500 * time.Millisecond, ReportsBackgroundTasks: false, ReportsSteps: false},
		Recovery:              harness.ByServer,
		ModelDiscovery:        true,
		Activity:              true,
		ToolImages:            true,
		ConversationIsSession: true,
		Chat:                  true,
	})
}

func serverDeclaration() appserver.Declaration {
	return appserver.Declaration{
		Protocol:                 appserver.Protocol,
		Executable:               defaultExecutable,
		ExecutableEnv:            executableEnvVar,
		ServeArgs:                []string{"serve"},
		HomeEnv:                  "SIGMA_HOME",
		ServeEnv:                 []string{"SIGMA_CLAUDE_ENTRYPOINT=attn"},
		DefaultHome:              ".sigma",
		SocketName:               "sigma.sock",
		Abilities:                []appserver.Ability{appserver.AbilityCompact, appserver.AbilityWatch, appserver.AbilitySteer, appserver.AbilityInterrupt, appserver.AbilityQuestionSafe, appserver.AbilityTimeline, appserver.AbilityAccounts},
		CallerConversationEnv:    "SIGMA_ROOT_CONVERSATION",
		CallerConversationHeader: "Sigma-Root-Conversation",
		OnClose:                  "interrupt",
		Recovery:                 "last-run",
	}
}

func splitModel(named string) (provider, model string) {
	model = strings.TrimSpace(named)
	if provider, name, split := strings.Cut(model, "/"); split {
		return provider, name
	}
	return "", model
}
