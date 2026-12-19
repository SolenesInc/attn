package claudesdk

import (
	"context"
	"io"
	"syscall"
)

// Launch is how to start the CLI for one query: the executable, its arguments after the executable, its
// environment as K=V pairs, and its working directory, empty for the caller's own.
type Launch struct {
	Command string
	Args    []string
	Env     []string
	Dir     string

	options    Options
	initialize []byte
}

// ExecutableNotFoundError ends a query whose CLI executable is not there, before any process starts.
type ExecutableNotFoundError struct{ Path string }

func (e *ExecutableNotFoundError) Error() string {
	return "claudesdk: Claude Code executable not found at " + e.Path
}

func (e *ExecutableNotFoundError) Kind() ErrorKind {
	return ErrorKind{Name: "ReferenceError", Fields: Record[any]{
		{Key: "errorClass", Value: "executable_not_found"}, {Key: "code", Value: "ENOENT"},
	}}
}

// LaunchFailedError ends a query whose cwd does not exist, before any process starts (sweep cwd#2).
type LaunchFailedError struct{ Cwd string }

func (e *LaunchFailedError) Error() string {
	return "claudesdk: cannot start Claude Code in " + e.Cwd + ", which does not exist"
}

func (e *LaunchFailedError) Kind() ErrorKind {
	return ErrorKind{Name: "ReferenceError", Fields: Record[any]{
		{Key: "errorClass", Value: "executable_launch_failed"}, {Key: "code", Value: "ENOENT"},
	}}
}

// OptionError refuses Options before any CLI starts, where the SDK refuses them.
type OptionError struct{ Option, Reason string }

func (e *OptionError) Error() string { return "claudesdk: " + e.Option + ": " + e.Reason }

// SpawnOptions is what the spawn hook receives: the command line and environment the SDK would start, and Signal,
// which ends once the SDK's graceful close after an abort has run: stdin ended and CloseGrace passed. A close without
// an abort never ends it, as sdk.d.ts says of SpawnOptions.signal.
type SpawnOptions struct {
	Command string
	Args    []string
	Cwd     string
	Env     []string
	Signal  context.Context
}

// SpawnedProcess is a CLI the spawn hook started.
type SpawnedProcess interface {
	Stdin() io.WriteCloser
	Stdout() io.ReadCloser
	Stderr() io.ReadCloser
	Signal(sig syscall.Signal) error
	// Wait returns once the process ended: its exit code, or the signal that ended it.
	Wait() (code Opt[int], signal string)
}

type SpawnClaudeCodeProcess func(SpawnOptions) (SpawnedProcess, error)

// Prepare turns Options into the CLI's command line and environment for query(), or refuses them as the SDK does.
// hostEnv is the environment the CLI inherits when Options.Env is nil.
func Prepare(o Options, hostEnv []string) (Launch, error) { return prepare(o, hostEnv, false) }

// PrepareStartup is Prepare for startup(), which also asks the CLI for its startup marks.
func PrepareStartup(o Options, hostEnv []string) (Launch, error) { return prepare(o, hostEnv, true) }

func prepare(o Options, hostEnv []string, startup bool) (Launch, error) {
	for _, refuse := range refusals {
		if err := refuse(&o); err != nil {
			return Launch{}, err
		}
	}
	var args []string
	for _, row := range argvTable {
		args = append(args, row.emit(&o)...)
	}
	e := newEnviron(o, hostEnv, startup)
	for _, row := range envTable {
		row.apply(&o, e)
	}
	return Launch{
		Command:    o.PathToClaudeCodeExecutable.Or("claude"),
		Args:       args,
		Env:        e.vars,
		Dir:        o.Cwd.Or(""),
		options:    o,
		initialize: initializeRequest(&o),
	}, nil
}

// refusals hold each family's checks of Options that the SDK refuses before it starts a CLI.
var refusals = []func(*Options) error{refuseSpawn, refuseSettings, refuseSessions, refuseMcp, refusePermissions}

// argvRow is one place in the SDK's argv: rows names the manifest rows it shows as, and emit writes its tokens,
// none when its options are absent. argvTable is in the order the SDK writes argv, as the options sweep
// (corpus/sweep.jsonl) and the recordings show it; rows no case shows together keep an order no case contradicts.
type argvRow struct {
	rows   []string
	family string
	emit   func(*Options) []string
}

var argvTable = []argvRow{
	{[]string{"member:Options.executableArgs"}, "spawn", argvExecutableArgs},
	{[]string{"capture.argv:--output-format+"}, "spawn", argvOutputFormat},
	{[]string{"capture.argv:--verbose"}, "spawn", argvVerbose},
	{[]string{"capture.argv:--input-format+"}, "spawn", argvInputFormat},
	{[]string{"capture.argv:--thinking="}, "spawn", argvThinking},
	{[]string{"capture.argv:--max-thinking-tokens="}, "spawn", argvMaxThinkingTokens},
	{[]string{"capture.argv:--thinking-display="}, "spawn", argvThinkingDisplay},
	{[]string{"capture.argv:--effort="}, "spawn", argvEffort},
	{[]string{"capture.argv:--max-turns="}, "spawn", argvMaxTurns},
	{[]string{"capture.argv:--max-budget-usd="}, "spawn", argvMaxBudgetUsd},
	{[]string{"capture.argv:--task-budget="}, "spawn", argvTaskBudget},
	{[]string{"capture.argv:--model="}, "spawn", argvModel},
	{[]string{"capture.argv:--betas="}, "spawn", argvBetas},
	{[]string{"capture.argv:--agent="}, "settings", argvAgent},
	{[]string{"capture.argv:--debug"}, "spawn", argvDebug},
	{[]string{"capture.argv:--json-schema="}, "spawn", argvJsonSchema},
	{[]string{"capture.argv:--debug-file="}, "spawn", argvDebugFile},
	{[]string{"capture.argv:--permission-prompt-tool="}, "spawn", argvPermissionPromptTool},
	{[]string{"capture.argv:--permission-prompts="}, "permissions", argvPermissionPrompts},
	{[]string{"capture.argv:--continue"}, "sessions", argvContinue},
	{[]string{"capture.argv:--mcp-config+"}, "mcp", argvMcpConfig},
	{[]string{"capture.argv:--resume="}, "sessions", argvResume},
	{[]string{"capture.argv:--allowedTools="}, "settings", argvAllowedTools},
	{[]string{"capture.argv:--disallowedTools="}, "spawn", argvDisallowedTools},
	{[]string{"capture.argv:--tools="}, "spawn", argvTools},
	{[]string{"capture.argv:--setting-sources="}, "settings", argvSettingSources},
	{[]string{"capture.argv:--strict-mcp-config"}, "mcp", argvStrictMcpConfig},
	{[]string{"capture.argv:--permission-mode="}, "spawn", argvPermissionMode},
	{[]string{"capture.argv:--allow-dangerously-skip-permissions"}, "permissions", argvAllowDangerouslySkipPermissions},
	{[]string{"capture.argv:--fallback-model="}, "errors", argvFallbackModel},
	{[]string{"capture.argv:--include-hook-events"}, "spawn", argvIncludeHookEvents},
	{[]string{"capture.argv:--include-partial-messages"}, "spawn", argvIncludePartialMessages},
	{[]string{"capture.argv:--add-dir="}, "spawn", argvAddDir},
	{[]string{"capture.argv:--project-config-root="}, "spawn", argvProjectConfigRoot},
	{[]string{"capture.argv:--await-initialize"}, "mcp", argvAwaitInitialize},
	{[]string{"capture.argv:--initialize-fields="}, "settings", argvInitializeFields},
	{[]string{"capture.argv:--plugin-dir="}, "settings", argvPluginDir},
	{[]string{"capture.argv:--fork-session"}, "sessions", argvForkSession},
	{[]string{"capture.argv:--plugin-dir-no-mcp="}, "settings", argvPluginDirNoMcp},
	{[]string{"capture.argv:--resume-session-at="}, "sessions", argvResumeSessionAt},
	{[]string{"capture.argv:--resume-drops-turn="}, "sessions", argvResumeDropsTurn},
	{[]string{"capture.argv:--no-session-persistence"}, "sessions", argvNoSessionPersistence},
	{[]string{"capture.argv:--session-id="}, "sessions", argvSessionId},
	{[]string{"capture.argv:--managed-settings+"}, "settings", argvManagedSettings},
	{[]string{"member:Options.extraArgs", "capture.argv:--name+", "capture.argv:--replay-user-messages"}, "spawn", argvExtraArgs},
	{[]string{"capture.argv:--settings+"}, "settings", argvSettings},
}

// envRow is one of the SDK's rules for the CLI's environment, named by the capture row that shows it.
type envRow struct {
	row    string
	family string
	apply  func(*Options, *environ)
}

var envTable = []envRow{
	{"capture.env:BUN_ENABLE_CRASH_REPORTING", "spawn", envBunEnableCrashReporting},
	{"capture.env:CLAUDE_AGENT_SDK_CLIENT_APP", "spawn", envClaudeAgentSdkClientApp},
	{"capture.env:CLAUDE_AGENT_SDK_VERSION", "spawn", envClaudeAgentSdkVersion},
	{"capture.env:CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES", "spawn", envClaudeCodeAgentProgressSummaries},
	{"capture.env:CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "sessions", envClaudeCodeEnableSdkFileCheckpointing},
	{"capture.env:CLAUDE_CODE_ENTRYPOINT", "spawn", envClaudeCodeEntrypoint},
	{"capture.env:CLAUDE_CODE_QUESTION_EXTENDED", "spawn", envClaudeCodeQuestionExtended},
	{"capture.env:CLAUDE_CODE_QUESTION_OPTIONAL_DESCRIPTIONS", "spawn", envClaudeCodeQuestionOptionalDescriptions},
	{"capture.env:CLAUDE_CODE_QUESTION_PREVIEW_FORMAT", "spawn", envClaudeCodeQuestionPreviewFormat},
	{"capture.env:CLAUDE_CODE_SDK_READS_SESSION_STATE", "spawn", envClaudeCodeSdkReadsSessionState},
	{"capture.env:CLAUDE_CODE_SDK_READS_STARTUP_MARKS", "spawn", envClaudeCodeSdkReadsStartupMarks},
	{"capture.env:Claude_Code_Sdk_Reads_Session_State", "spawn", envReadsSessionStateAnyCase},
	{"capture.env:DEBUG", "spawn", envDebug},
	{"capture.env:EMPTY_VALUE", "spawn", envEmptyValue},
	{"capture.env:NODE_OPTIONS", "spawn", envNodeOptions},
	{"capture.env:NoDefaultCurrentDirectoryInExePath", "spawn", envNoDefaultCurrentDirectoryInExePath},
	{"capture.env:PARENT_ONLY", "spawn", envParentOnly},
	{"capture.env:USER", "spawn", envUser},
}
