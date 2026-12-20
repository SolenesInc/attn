package claudesdk

import (
	"context"
	"encoding/json"
	"strconv"
)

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

var HookEvents = []HookEvent{
	HookPreToolUse, HookPostToolUse, HookPostToolUseFailure, HookPostToolBatch, HookNotification, HookUserPromptSubmit,
	HookUserPromptExpansion, HookSessionStart, HookSessionEnd, HookStop, HookStopFailure, HookInterrupt,
	HookSubagentStart, HookSubagentStop, HookPreCompact, HookPostCompact, HookPreModelSwitch, HookPostModelSwitch,
	HookPermissionRequest, HookPermissionDenied, HookSetup, HookTeammateIdle, HookTaskCreated, HookTaskCompleted,
	HookElicitation, HookElicitationResult, HookConfigChange, HookWorktreeCreate, HookWorktreeRemove,
	HookInstructionsLoaded, HookCwdChanged, HookFileChanged, HookDirectoryAdded, HookMessageDisplay,
	HookPreSkillShellCommand,
}

type ExitReason = string

const (
	ExitClear           ExitReason = "clear"
	ExitResume          ExitReason = "resume"
	ExitLogout          ExitReason = "logout"
	ExitPromptInputExit ExitReason = "prompt_input_exit"
	ExitOther           ExitReason = "other"
)

var ExitReasons = []ExitReason{ExitClear, ExitResume, ExitLogout, ExitPromptInputExit, ExitOther}

type HookPermissionDecision = string

const (
	HookAllow HookPermissionDecision = "allow"
	HookDeny  HookPermissionDecision = "deny"
	HookAsk   HookPermissionDecision = "ask"
	HookDefer HookPermissionDecision = "defer"
)

type HookInput = json.RawMessage

type HookJSONOutput = json.RawMessage

// HookCallback answers one hook_callback. A nil HookJSONOutput is a hook that returns nothing, as a TypeScript hook
// with no return statement does, and json null is one that returns null; the SDK answers the CLI for both.
type HookCallback func(ctx context.Context, input HookInput, toolUseID Opt[string]) (HookJSONOutput, error)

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

func HookCallbacks(o Options) map[string]HookCallback {
	_, byID := registerHooks(o)
	return byID
}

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

type HooksNotAppliedError struct{}

func (*HooksNotAppliedError) Error() string {
	return "claudesdk: Claude Code did not confirm it applies the onFailure: 'block' hooks sent in initialize"
}

func (*HooksNotAppliedError) Kind() ErrorKind { return ErrorKind{Name: "Error"} }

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
