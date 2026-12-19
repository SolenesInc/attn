package claudesdk

import (
	"bytes"
	"encoding/json"
	"reflect"
	"strings"
)

type spawnState struct{}

// ToolsOption is Options.tools: the built-in tools by name, where an empty list turns every one off, or a preset.
type ToolsOption struct {
	Names  []string
	Preset string
}

func ToolNames(names ...string) ToolsOption {
	if names == nil {
		names = []string{}
	}
	return ToolsOption{Names: names}
}

// ToolsPresetClaudeCode is Claude Code's default tools, the preset {type: 'preset', preset: 'claude_code'}.
var ToolsPresetClaudeCode = ToolsOption{Preset: "claude_code"}

func (t ToolsOption) MarshalJSON() ([]byte, error) {
	if t.Names != nil {
		return json.Marshal(t.Names)
	}
	return json.Marshal(struct {
		Type   string `json:"type"`
		Preset string `json:"preset"`
	}{"preset", t.Preset})
}

func (t *ToolsOption) UnmarshalJSON(b []byte) error {
	if bytes.HasPrefix(bytes.TrimSpace(b), []byte("[")) {
		*t = ToolsOption{Names: []string{}}
		return json.Unmarshal(b, &t.Names)
	}
	var preset struct {
		Preset string `json:"preset"`
	}
	if err := json.Unmarshal(b, &preset); err != nil {
		return err
	}
	*t = ToolsOption{Preset: preset.Preset}
	return nil
}

// ThinkingConfig is Options.thinking, one of ThinkingAdaptive, ThinkingEnabled and ThinkingDisabled by Type.
type ThinkingConfig struct {
	Type         string       `json:"type"`
	BudgetTokens Opt[float64] `json:"budgetTokens,omitzero"`
	Display      Opt[string]  `json:"display,omitzero"`
}

const (
	ThinkingAdaptive = "adaptive"
	ThinkingEnabled  = "enabled"
	ThinkingDisabled = "disabled"
)

type TaskBudget struct {
	Total float64 `json:"total"`
}

// OutputFormat is Options.outputFormat; json_schema is its one Type.
type OutputFormat struct {
	Type   string          `json:"type"`
	Schema json.RawMessage `json:"schema"`
}

const OutputFormatJSONSchema = "json_schema"

// EffortLevel values are the ones sdk.d.ts names; Options.Effort passes any other string through, as the SDK does.
const (
	EffortLow    = "low"
	EffortMedium = "medium"
	EffortHigh   = "high"
	EffortXHigh  = "xhigh"
	EffortMax    = "max"
)

// SdkBetaContext1M is the one beta sdk.d.ts names; Options.Betas passes any other string through.
const SdkBetaContext1M = "context-1m-2025-08-07"

func argvExecutableArgs(o *Options) []string { return o.ExecutableArgs.Or(nil) }

func argvOutputFormat(o *Options) []string { return []string{"--output-format", "stream-json"} }

func argvVerbose(o *Options) []string { return []string{"--verbose"} }

func argvInputFormat(o *Options) []string { return []string{"--input-format", "stream-json"} }

func argvThinking(o *Options) []string {
	t, ok := o.Thinking.Get()
	if !ok {
		if tokens, ok := o.MaxThinkingTokens.Get(); ok && tokens == 0 {
			return []string{"--thinking=" + ThinkingDisabled}
		}
		return nil
	}
	switch t.Type {
	case ThinkingAdaptive:
		return []string{"--thinking=" + ThinkingAdaptive}
	case ThinkingEnabled:
		if t.BudgetTokens.IsZero() {
			return []string{"--thinking=" + ThinkingAdaptive}
		}
	case ThinkingDisabled:
		return []string{"--thinking=" + ThinkingDisabled}
	}
	return nil
}

func argvMaxThinkingTokens(o *Options) []string {
	if t, ok := o.Thinking.Get(); ok {
		if budget, ok := t.BudgetTokens.Get(); ok && t.Type == ThinkingEnabled {
			return []string{"--max-thinking-tokens=" + jsNumber(budget)}
		}
		return nil
	}
	if tokens, ok := o.MaxThinkingTokens.Get(); ok && tokens != 0 {
		return []string{"--max-thinking-tokens=" + jsNumber(tokens)}
	}
	return nil
}

func argvThinkingDisplay(o *Options) []string {
	t, ok := o.Thinking.Get()
	if !ok || t.Type == ThinkingDisabled {
		return nil
	}
	if display, ok := t.Display.Get(); ok {
		return []string{"--thinking-display=" + display}
	}
	return nil
}

func argvEffort(o *Options) []string { return valueFlag("--effort", o.Effort.Or("")) }

func argvMaxTurns(o *Options) []string {
	if turns := o.MaxTurns.Or(0); turns != 0 {
		return []string{"--max-turns=" + jsNumber(turns)}
	}
	return nil
}

func argvMaxBudgetUsd(o *Options) []string {
	if budget, ok := o.MaxBudgetUSD.Get(); ok {
		return []string{"--max-budget-usd=" + jsNumber(budget)}
	}
	return nil
}

func argvTaskBudget(o *Options) []string {
	if budget, ok := o.TaskBudget.Get(); ok {
		return []string{"--task-budget=" + jsNumber(budget.Total)}
	}
	return nil
}

func argvModel(o *Options) []string { return valueFlag("--model", o.Model.Or("")) }

func argvBetas(o *Options) []string { return listFlag("--betas", o.Betas.Or(nil)) }

func argvDebug(o *Options) []string {
	if o.Debug.Or(false) {
		return []string{"--debug"}
	}
	return nil
}

func argvJsonSchema(o *Options) []string {
	format, ok := o.OutputFormat.Get()
	if !ok || format.Type != OutputFormatJSONSchema || len(format.Schema) == 0 {
		return nil
	}
	return []string{"--json-schema=" + jsonStringify(format.Schema)}
}

func argvDebugFile(o *Options) []string { return valueFlag("--debug-file", o.DebugFile.Or("")) }

func argvPermissionPromptTool(o *Options) []string {
	if o.CanUseTool != nil {
		return []string{"--permission-prompt-tool=stdio"}
	}
	return valueFlag("--permission-prompt-tool", o.PermissionPromptToolName.Or(""))
}

func argvDisallowedTools(o *Options) []string {
	return listFlag("--disallowedTools", o.DisallowedTools.Or(nil))
}

func argvTools(o *Options) []string {
	tools, ok := o.Tools.Get()
	switch {
	case !ok:
		return nil
	case tools.Names != nil:
		return []string{"--tools=" + strings.Join(tools.Names, ",")}
	case tools.Preset == "claude_code":
		return []string{"--tools=default"}
	}
	return nil
}

func argvPermissionMode(o *Options) []string {
	return valueFlag("--permission-mode", o.PermissionMode.Or(""))
}

func argvIncludeHookEvents(o *Options) []string {
	if o.IncludeHookEvents.Or(false) {
		return []string{"--include-hook-events"}
	}
	return nil
}

func argvIncludePartialMessages(o *Options) []string {
	if o.IncludePartialMessages.Or(false) {
		return []string{"--include-partial-messages"}
	}
	return nil
}

func argvAddDir(o *Options) []string {
	var args []string
	for _, dir := range o.AdditionalDirectories.Or(nil) {
		args = append(args, "--add-dir="+dir)
	}
	return args
}

func argvProjectConfigRoot(o *Options) []string {
	if root, ok := o.ProjectConfigRoot.Get(); ok {
		return []string{"--project-config-root=" + root}
	}
	return nil
}

func argvExtraArgs(o *Options) []string {
	var args []string
	for _, f := range o.ExtraArgs.Or(nil) {
		value, ok := f.Value.Get()
		switch {
		case !ok:
			args = append(args, "--"+f.Key)
		case strings.HasPrefix(value, "-"):
			args = append(args, "--"+f.Key+"="+value)
		default:
			args = append(args, "--"+f.Key, value)
		}
	}
	return args
}

func refuseSpawn(o *Options) error {
	if fallback := o.FallbackModel.Or(""); fallback != "" && fallback == o.Model.Or("") {
		return &OptionError{Option: "fallbackModel", Reason: "equals model; pick another fallback or leave it unset"}
	}
	return refuseUnsendable(o)
}

// refuseUnsendable refuses an option with no JSON form, as the SDK refuses one it cannot send to Claude Code.
func refuseUnsendable(o *Options) error {
	v := reflect.ValueOf(*o)
	for i, field := range reflect.VisibleFields(v.Type()) {
		name, _, _ := strings.Cut(field.Tag.Get("json"), ",")
		if name == "" || name == "-" {
			continue
		}
		if _, err := json.Marshal(v.Field(i).Interface()); err != nil {
			return &OptionError{Option: name, Reason: "cannot be sent to Claude Code: " + err.Error()}
		}
	}
	return nil
}

func valueFlag(flag, value string) []string {
	if value == "" {
		return nil
	}
	return []string{flag + "=" + value}
}

func listFlag(flag string, values []string) []string {
	if len(values) == 0 {
		return nil
	}
	return []string{flag + "=" + strings.Join(values, ",")}
}
