package claudesdk

import "encoding/json"

type spawnState struct{}

type (
	ToolsOption    = json.RawMessage
	ThinkingConfig = json.RawMessage
	TaskBudget     = json.RawMessage
	OutputFormat   = json.RawMessage
)

func argvExecutableArgs(o *Options) []string { return nil }

func argvOutputFormat(o *Options) []string { return []string{"--output-format", "stream-json"} }

func argvVerbose(o *Options) []string { return []string{"--verbose"} }

func argvInputFormat(o *Options) []string { return []string{"--input-format", "stream-json"} }

func argvThinking(o *Options) []string { return nil }

func argvMaxThinkingTokens(o *Options) []string { return nil }

func argvThinkingDisplay(o *Options) []string { return nil }

func argvEffort(o *Options) []string { return nil }

func argvMaxTurns(o *Options) []string { return nil }

func argvMaxBudgetUsd(o *Options) []string { return nil }

func argvTaskBudget(o *Options) []string { return nil }

func argvModel(o *Options) []string { return nil }

func argvBetas(o *Options) []string { return nil }

func argvDebug(o *Options) []string { return nil }

func argvJsonSchema(o *Options) []string { return nil }

func argvDebugFile(o *Options) []string { return nil }

func argvPermissionPromptTool(o *Options) []string { return nil }

func argvDisallowedTools(o *Options) []string { return nil }

func argvTools(o *Options) []string { return nil }

func argvPermissionMode(o *Options) []string { return nil }

func argvIncludeHookEvents(o *Options) []string { return nil }

func argvIncludePartialMessages(o *Options) []string { return nil }

func argvAddDir(o *Options) []string { return nil }

func argvProjectConfigRoot(o *Options) []string { return nil }

func argvExtraArgs(o *Options) []string { return nil }

func refuseSpawn(o *Options) error { return nil }
