package claudesdk

import (
	"slices"
	"strings"
)

// environ is the CLI's environment as the SDK builds it: the caller's env option when given, which replaces the
// parent's, else the parent's.
type environ struct {
	vars     []string
	replaced bool
	startup  bool
}

func newEnviron(o Options, hostEnv []string, startup bool) *environ {
	if o.Env != nil {
		return &environ{vars: slices.Clone(o.Env), replaced: true, startup: startup}
	}
	return &environ{vars: slices.Clone(hostEnv), startup: startup}
}

func (e *environ) has(key string) bool {
	return slices.ContainsFunc(e.vars, func(kv string) bool { return strings.HasPrefix(kv, key+"=") })
}

func (e *environ) hasAnyCase(key string) bool {
	return slices.ContainsFunc(e.vars, func(kv string) bool {
		k, _, _ := strings.Cut(kv, "=")
		return strings.EqualFold(k, key)
	})
}

func (e *environ) set(key, value string) {
	e.unset(key)
	e.vars = append(e.vars, key+"="+value)
}

func (e *environ) setIfUnset(key, value string) {
	if !e.has(key) {
		e.set(key, value)
	}
}

func (e *environ) unset(key string) {
	e.vars = slices.DeleteFunc(e.vars, func(kv string) bool { return strings.HasPrefix(kv, key+"=") })
}

// ToolConfig is Options.toolConfig.
type ToolConfig struct {
	AskUserQuestion Opt[AskUserQuestionConfig] `json:"askUserQuestion,omitzero"`
}

type AskUserQuestionConfig struct {
	PreviewFormat Opt[string] `json:"previewFormat,omitzero"`
}

const (
	PreviewFormatMarkdown = "markdown"
	PreviewFormatHTML     = "html"
)

// EntrypointSDK is the CLAUDE_CODE_ENTRYPOINT the SDK names itself with when the environment names none.
const EntrypointSDK = "sdk-ts"

func envBunEnableCrashReporting(o *Options, e *environ) {
	e.setIfUnset("BUN_ENABLE_CRASH_REPORTING", "0")
}

func envClaudeAgentSdkClientApp(o *Options, e *environ) {}

func envClaudeAgentSdkVersion(o *Options, e *environ) {
	e.setIfUnset("CLAUDE_AGENT_SDK_VERSION", Pinned.SDK)
}

func envClaudeCodeAgentProgressSummaries(o *Options, e *environ) {
	if !e.replaced {
		e.unset("CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES")
	}
}

func envClaudeCodeEntrypoint(o *Options, e *environ) {
	e.setIfUnset("CLAUDE_CODE_ENTRYPOINT", EntrypointSDK)
}

func envClaudeCodeQuestionExtended(o *Options, e *environ) {
	if !e.replaced {
		e.unset("CLAUDE_CODE_QUESTION_EXTENDED")
	}
}

func envClaudeCodeQuestionOptionalDescriptions(o *Options, e *environ) {
	if !e.replaced {
		e.unset("CLAUDE_CODE_QUESTION_OPTIONAL_DESCRIPTIONS")
	}
}

func envClaudeCodeQuestionPreviewFormat(o *Options, e *environ) {
	config, _ := o.ToolConfig.Get()
	question, _ := config.AskUserQuestion.Get()
	if format, ok := question.PreviewFormat.Get(); ok {
		e.set("CLAUDE_CODE_QUESTION_PREVIEW_FORMAT", format)
	}
}

func envClaudeCodeSdkReadsSessionState(o *Options, e *environ) {
	if !e.hasAnyCase("CLAUDE_CODE_SDK_READS_SESSION_STATE") {
		e.set("CLAUDE_CODE_SDK_READS_SESSION_STATE", "1")
	}
}

func envClaudeCodeSdkReadsStartupMarks(o *Options, e *environ) {
	if e.startup {
		e.setIfUnset("CLAUDE_CODE_SDK_READS_STARTUP_MARKS", "1")
	}
}

func envReadsSessionStateAnyCase(o *Options, e *environ) {}

func envDebug(o *Options, e *environ) { e.unset("DEBUG") }

func envEmptyValue(o *Options, e *environ) {}

func envNodeOptions(o *Options, e *environ) { e.unset("NODE_OPTIONS") }

func envNoDefaultCurrentDirectoryInExePath(o *Options, e *environ) {
	if !e.replaced {
		e.set("NoDefaultCurrentDirectoryInExePath", "1")
	}
}

func envParentOnly(o *Options, e *environ) {}

func envUser(o *Options, e *environ) {}
