package claudesdk

import (
	"context"
	"encoding/json"
	"strconv"
)

// HookEvent names an event the CLI runs hooks for: a key of Options.Hooks.
type HookEvent = string

const (
	HookPreToolUse           HookEvent = "PreToolUse"
	HookPostToolUse          HookEvent = "PostToolUse"
	HookPostToolUseFailure   HookEvent = "PostToolUseFailure"
	HookPostToolBatch        HookEvent = "PostToolBatch"
	HookNotification         HookEvent = "Notification"
	HookUserPromptSubmit     HookEvent = "UserPromptSubmit"
	HookUserPromptExpansion  HookEvent = "UserPromptExpansion"
	HookSessionStart         HookEvent = "SessionStart"
	HookSessionEnd           HookEvent = "SessionEnd"
	HookStop                 HookEvent = "Stop"
	HookStopFailure          HookEvent = "StopFailure"
	HookInterrupt            HookEvent = "Interrupt"
	HookSubagentStart        HookEvent = "SubagentStart"
	HookSubagentStop         HookEvent = "SubagentStop"
	HookPreCompact           HookEvent = "PreCompact"
	HookPostCompact          HookEvent = "PostCompact"
	HookPreModelSwitch       HookEvent = "PreModelSwitch"
	HookPostModelSwitch      HookEvent = "PostModelSwitch"
	HookPermissionRequest    HookEvent = "PermissionRequest"
	HookPermissionDenied     HookEvent = "PermissionDenied"
	HookSetup                HookEvent = "Setup"
	HookTeammateIdle         HookEvent = "TeammateIdle"
	HookTaskCreated          HookEvent = "TaskCreated"
	HookTaskCompleted        HookEvent = "TaskCompleted"
	HookElicitation          HookEvent = "Elicitation"
	HookElicitationResult    HookEvent = "ElicitationResult"
	HookConfigChange         HookEvent = "ConfigChange"
	HookWorktreeCreate       HookEvent = "WorktreeCreate"
	HookWorktreeRemove       HookEvent = "WorktreeRemove"
	HookInstructionsLoaded   HookEvent = "InstructionsLoaded"
	HookCwdChanged           HookEvent = "CwdChanged"
	HookFileChanged          HookEvent = "FileChanged"
	HookDirectoryAdded       HookEvent = "DirectoryAdded"
	HookMessageDisplay       HookEvent = "MessageDisplay"
	HookPreSkillShellCommand HookEvent = "PreSkillShellCommand"
)

// HookEvents is the SDK's HOOK_EVENTS, in its order.
var HookEvents = []HookEvent{
	HookPreToolUse, HookPostToolUse, HookPostToolUseFailure, HookPostToolBatch, HookNotification, HookUserPromptSubmit,
	HookUserPromptExpansion, HookSessionStart, HookSessionEnd, HookStop, HookStopFailure, HookInterrupt,
	HookSubagentStart, HookSubagentStop, HookPreCompact, HookPostCompact, HookPreModelSwitch, HookPostModelSwitch,
	HookPermissionRequest, HookPermissionDenied, HookSetup, HookTeammateIdle, HookTaskCreated, HookTaskCompleted,
	HookElicitation, HookElicitationResult, HookConfigChange, HookWorktreeCreate, HookWorktreeRemove,
	HookInstructionsLoaded, HookCwdChanged, HookFileChanged, HookDirectoryAdded, HookMessageDisplay,
	HookPreSkillShellCommand,
}

// ExitReason is why a session ended, as SessionEndHookInput.reason gives it.
type ExitReason = string

const (
	ExitClear           ExitReason = "clear"
	ExitResume          ExitReason = "resume"
	ExitLogout          ExitReason = "logout"
	ExitPromptInputExit ExitReason = "prompt_input_exit"
	ExitOther           ExitReason = "other"
)

// ExitReasons is the SDK's EXIT_REASONS, in its order.
var ExitReasons = []ExitReason{ExitClear, ExitResume, ExitLogout, ExitPromptInputExit, ExitOther}

// HookPermissionDecision is a PreToolUse answer's hookSpecificOutput.permissionDecision.
type HookPermissionDecision = string

const (
	HookAllow HookPermissionDecision = "allow"
	HookDeny  HookPermissionDecision = "deny"
	HookAsk   HookPermissionDecision = "ask"
	HookDefer HookPermissionDecision = "defer"
)

// HookInput is what the CLI passes a hook callback: one of the SDK's *HookInput types, as JSON.
type HookInput = json.RawMessage

// HookJSONOutput is a hook callback's answer, a SyncHookJSONOutput or an AsyncHookJSONOutput as JSON. The CLI reads
// it as the callback returned it.
type HookJSONOutput = json.RawMessage

// HookCallback answers one call of a hook: input is the event's HookInput, toolUseID the call's tool_use_id when the
// CLI gave one. ctx ends when the query is aborted. An error is what a TypeScript callback throws.
type HookCallback func(ctx context.Context, input HookInput, toolUseID Opt[string]) (HookJSONOutput, error)

// HookCallbackMatcher is one matcher group of Options.Hooks: its callbacks run for each call of the event that
// Matcher matches, or for every call without one. Timeout is in seconds.
type HookCallbackMatcher struct {
	Matcher   Opt[string]
	Hooks     []HookCallback
	Timeout   Opt[float64]
	OnFailure Opt[string]
}

type sdkHookCallbackMatcher struct {
	Matcher         Opt[string]  `json:"matcher,omitzero"`
	HookCallbackIDs []string     `json:"hookCallbackIds"`
	Timeout         Opt[float64] `json:"timeout,omitzero"`
	OnFailure       Opt[string]  `json:"onFailure,omitzero"`
}

// HookCallbacks names each callback of Options.Hooks by the callback id the initialize request announces for it.
func HookCallbacks(o Options) map[string]HookCallback {
	_, byID := registerHooks(o)
	return byID
}

// registerHooks numbers the callbacks hook_0, hook_1, … in the order Options.Hooks lists its events, their matcher
// groups and their callbacks, and gives the initialize request's hooks field. An event with no matcher group is left
// out.
func registerHooks(o Options) (Record[[]sdkHookCallbackMatcher], map[string]HookCallback) {
	hooks, _ := o.Hooks.Get()
	request := Record[[]sdkHookCallbackMatcher]{}
	byID := map[string]HookCallback{}
	for _, event := range hooks {
		if len(event.Value) == 0 {
			continue
		}
		groups := make([]sdkHookCallbackMatcher, len(event.Value))
		for i, m := range event.Value {
			ids := make([]string, len(m.Hooks))
			for j, fn := range m.Hooks {
				ids[j] = "hook_" + strconv.Itoa(len(byID))
				byID[ids[j]] = fn
			}
			groups[i] = sdkHookCallbackMatcher{Matcher: m.Matcher, HookCallbackIDs: ids, Timeout: m.Timeout, OnFailure: m.OnFailure}
		}
		request = append(request, Field[[]sdkHookCallbackMatcher]{Key: event.Key, Value: groups})
	}
	return request, byID
}

// HooksNotAppliedError refuses a session with an onFailure: 'block' hook whose CLI answered initialize without
// hook_on_failure_supported, or with hooks_applied: false; the SDK throws a plain Error
// (hooks/on-failure-block-unsupported, hooks/on-failure-block-not-applied).
type HooksNotAppliedError struct{}

func (*HooksNotAppliedError) Error() string {
	return "claudesdk: Claude Code did not confirm it applies the onFailure: 'block' hooks sent in initialize"
}

func (*HooksNotAppliedError) Kind() ErrorKind { return ErrorKind{Name: "Error"} }

// HookOnFailureBlock is onFailure: 'block': a callback that throws blocks the tool use.
const HookOnFailureBlock = "block"

func hooksBlock(o *Options) bool {
	hooks, _ := o.Hooks.Get()
	for _, event := range hooks {
		for _, m := range event.Value {
			if m.OnFailure.Or("") == HookOnFailureBlock {
				return true
			}
		}
	}
	return false
}

func hooksApplied(answer json.RawMessage) bool {
	var a struct {
		Supported bool  `json:"hook_on_failure_supported"`
		Applied   *bool `json:"hooks_applied"`
	}
	return json.Unmarshal(answer, &a) == nil && a.Supported && (a.Applied == nil || *a.Applied)
}

func initHooks(o *Options) (any, bool) {
	request, _ := registerHooks(*o)
	return request, !o.Hooks.IsZero()
}
