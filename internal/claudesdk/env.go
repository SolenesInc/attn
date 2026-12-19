package claudesdk

import (
	"encoding/json"
	"slices"
	"strings"
)

// environ is the CLI's environment as the SDK builds it: the caller's env option when given, which replaces the
// parent's, else the parent's.
type environ struct {
	vars     []string
	replaced bool
}

func newEnviron(o Options, hostEnv []string) *environ {
	if o.Env != nil {
		return &environ{vars: slices.Clone(o.Env), replaced: true}
	}
	return &environ{vars: slices.Clone(hostEnv)}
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

func (e *environ) unset(key string) {
	e.vars = slices.DeleteFunc(e.vars, func(kv string) bool { return strings.HasPrefix(kv, key+"=") })
}

type ToolConfig = json.RawMessage

func envBunEnableCrashReporting(o *Options, e *environ) {
	if !e.has("BUN_ENABLE_CRASH_REPORTING") {
		e.set("BUN_ENABLE_CRASH_REPORTING", "0")
	}
}

func envClaudeAgentSdkClientApp(o *Options, e *environ) {}

func envClaudeAgentSdkVersion(o *Options, e *environ) {
	if !e.has("CLAUDE_AGENT_SDK_VERSION") {
		e.set("CLAUDE_AGENT_SDK_VERSION", Pinned.SDK)
	}
}

func envClaudeCodeAgentProgressSummaries(o *Options, e *environ) {}

func envClaudeCodeEntrypoint(o *Options, e *environ) {}

func envClaudeCodeQuestionExtended(o *Options, e *environ) {}

func envClaudeCodeQuestionOptionalDescriptions(o *Options, e *environ) {}

func envClaudeCodeQuestionPreviewFormat(o *Options, e *environ) {}

func envClaudeCodeSdkReadsSessionState(o *Options, e *environ) {
	if !e.hasAnyCase("CLAUDE_CODE_SDK_READS_SESSION_STATE") {
		e.set("CLAUDE_CODE_SDK_READS_SESSION_STATE", "1")
	}
}

func envClaudeCodeSdkReadsStartupMarks(o *Options, e *environ) {}

func envReadsSessionStateAnyCase(o *Options, e *environ) {}

func envDebug(o *Options, e *environ) {}

func envEmptyValue(o *Options, e *environ) {}

func envNodeOptions(o *Options, e *environ) {}

func envNoDefaultCurrentDirectoryInExePath(o *Options, e *environ) {
	if !e.replaced && !e.has("NoDefaultCurrentDirectoryInExePath") {
		e.set("NoDefaultCurrentDirectoryInExePath", "1")
	}
}

func envParentOnly(o *Options, e *environ) {}

func envUser(o *Options, e *environ) {}
