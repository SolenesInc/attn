package claudesdk

import "encoding/json"

// Options is the SDK's Options type: one field per member of Options in sdk.d.ts, in its order, under its TypeScript
// name in JSON. A field whose value is code (a callback, an abort controller, a session store, the spawn hook) or
// the environment, which Prepare takes as K=V pairs, has no JSON form.
//
// Env nil means the environment given to Prepare; a non-nil Env replaces it, as Options.env does.
type Options struct {
	AbortController                 Opt[AbortController]               `json:"-"`
	AdditionalDirectories           Opt[[]string]                      `json:"additionalDirectories,omitzero"`
	ProjectConfigRoot               Opt[string]                        `json:"projectConfigRoot,omitzero"`
	Agent                           Opt[string]                        `json:"agent,omitzero"`
	Agents                          Opt[Record[AgentDefinition]]       `json:"agents,omitzero"`
	AllowedTools                    Opt[[]string]                      `json:"allowedTools,omitzero"`
	CanUseTool                      CanUseTool                         `json:"-"`
	Continue                        Opt[bool]                          `json:"continue,omitzero"`
	Cwd                             Opt[string]                        `json:"cwd,omitzero"`
	DisallowedTools                 Opt[[]string]                      `json:"disallowedTools,omitzero"`
	ToolAliases                     Opt[Record[string]]                `json:"toolAliases,omitzero"`
	Tools                           Opt[ToolsOption]                   `json:"tools,omitzero"`
	Env                             []string                           `json:"-"`
	Executable                      Opt[string]                        `json:"executable,omitzero"`
	ExecutableArgs                  Opt[[]string]                      `json:"executableArgs,omitzero"`
	ExtraArgs                       Opt[Record[Null[string]]]          `json:"extraArgs,omitzero"`
	FallbackModel                   Opt[string]                        `json:"fallbackModel,omitzero"`
	EnableFileCheckpointing         Opt[bool]                          `json:"enableFileCheckpointing,omitzero"`
	ToolConfig                      Opt[ToolConfig]                    `json:"toolConfig,omitzero"`
	ForkSession                     Opt[bool]                          `json:"forkSession,omitzero"`
	Betas                           Opt[[]string]                      `json:"betas,omitzero"`
	Hooks                           Opt[Record[[]HookCallbackMatcher]] `json:"-"`
	OnElicitation                   OnElicitation                      `json:"-"`
	OnUserDialog                    OnUserDialog                       `json:"-"`
	SupportedDialogKinds            Opt[[]string]                      `json:"supportedDialogKinds,omitzero"`
	PerTaskStopAffordance           Opt[bool]                          `json:"perTaskStopAffordance,omitzero"`
	AskWhenAutoModeCannotCheck      Opt[bool]                          `json:"askWhenAutoModeCannotCheck,omitzero"`
	PersistSession                  Opt[bool]                          `json:"persistSession,omitzero"`
	SessionStore                    Opt[SessionStore]                  `json:"-"`
	SessionStoreFlush               Opt[SessionStoreFlush]             `json:"sessionStoreFlush,omitzero"`
	LoadTimeoutMs                   Opt[float64]                       `json:"loadTimeoutMs,omitzero"`
	IncludeHookEvents               Opt[bool]                          `json:"includeHookEvents,omitzero"`
	IncludePartialMessages          Opt[bool]                          `json:"includePartialMessages,omitzero"`
	ForwardSubagentText             Opt[bool]                          `json:"forwardSubagentText,omitzero"`
	VerbatimPrompts                 Opt[bool]                          `json:"verbatimPrompts,omitzero"`
	Thinking                        Opt[ThinkingConfig]                `json:"thinking,omitzero"`
	Effort                          Opt[string]                        `json:"effort,omitzero"`
	MaxThinkingTokens               Opt[float64]                       `json:"maxThinkingTokens,omitzero"`
	MaxTurns                        Opt[float64]                       `json:"maxTurns,omitzero"`
	MaxBudgetUSD                    Opt[float64]                       `json:"maxBudgetUsd,omitzero"`
	TaskBudget                      Opt[TaskBudget]                    `json:"taskBudget,omitzero"`
	McpServers                      Opt[Record[McpServerConfig]]       `json:"mcpServers,omitzero"`
	McpServersDelivery              Opt[string]                        `json:"mcpServersDelivery,omitzero"`
	Model                           Opt[string]                        `json:"model,omitzero"`
	OutputFormat                    Opt[OutputFormat]                  `json:"outputFormat,omitzero"`
	PathToClaudeCodeExecutable      Opt[string]                        `json:"pathToClaudeCodeExecutable,omitzero"`
	PermissionMode                  Opt[string]                        `json:"permissionMode,omitzero"`
	PlanModeInstructions            Opt[string]                        `json:"planModeInstructions,omitzero"`
	AllowDangerouslySkipPermissions Opt[bool]                          `json:"allowDangerouslySkipPermissions,omitzero"`
	PermissionPromptToolName        Opt[string]                        `json:"permissionPromptToolName,omitzero"`
	PermissionPrompts               Opt[string]                        `json:"permissionPrompts,omitzero"`
	Plugins                         Opt[[]SdkPluginConfig]             `json:"plugins,omitzero"`
	PluginDelivery                  Opt[string]                        `json:"pluginDelivery,omitzero"`
	PromptSuggestions               Opt[bool]                          `json:"promptSuggestions,omitzero"`
	AgentProgressSummaries          Opt[bool]                          `json:"agentProgressSummaries,omitzero"`
	Resume                          Opt[string]                        `json:"resume,omitzero"`
	SessionID                       Opt[string]                        `json:"sessionId,omitzero"`
	ResumeSessionAt                 Opt[string]                        `json:"resumeSessionAt,omitzero"`
	ResumeDropsTurn                 Opt[string]                        `json:"resumeDropsTurn,omitzero"`
	Sandbox                         Opt[SandboxSettings]               `json:"sandbox,omitzero"`
	Settings                        Opt[SettingsOption]                `json:"settings,omitzero"`
	ManagedSettings                 Opt[Settings]                      `json:"managedSettings,omitzero"`
	SettingsDelivery                Opt[string]                        `json:"settingsDelivery,omitzero"`
	SettingSources                  Opt[[]string]                      `json:"settingSources,omitzero"`
	Skills                          Opt[SkillsOption]                  `json:"skills,omitzero"`
	Debug                           Opt[bool]                          `json:"debug,omitzero"`
	DebugFile                       Opt[string]                        `json:"debugFile,omitzero"`
	Stderr                          func(data string)                  `json:"-"`
	StrictMcpConfig                 Opt[bool]                          `json:"strictMcpConfig,omitzero"`
	SystemPrompt                    Opt[SystemPrompt]                  `json:"systemPrompt,omitzero"`
	Title                           Opt[string]                        `json:"title,omitzero"`
	SpawnClaudeCodeProcess          SpawnClaudeCodeProcess             `json:"-"`
}

// UnmarshalJSON reads Options as a scenario or a caller writes them in JSON: env is an object of variables, where a
// null value leaves the variable out.
func (o *Options) UnmarshalJSON(b []byte) error {
	type plain Options
	if err := json.Unmarshal(b, (*plain)(o)); err != nil {
		return err
	}
	var env struct {
		Env *Record[Null[string]] `json:"env"`
	}
	if err := json.Unmarshal(b, &env); err != nil || env.Env == nil {
		return err
	}
	o.Env = []string{}
	for _, f := range *env.Env {
		if value, ok := f.Value.Get(); ok {
			o.Env = append(o.Env, f.Key+"="+value)
		}
	}
	return nil
}
