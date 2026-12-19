package claudesdk

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math"
	"reflect"
	"strconv"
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
	return []string{"--json-schema=" + jsonText(format.Schema)}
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

// jsNumber writes f as JavaScript's String(f) does, which is how the SDK writes a number into argv.
func jsNumber(f float64) string {
	if f == 0 {
		return "0"
	}
	if a := math.Abs(f); a >= 1e21 || a < 1e-6 {
		mantissa, exponent, _ := strings.Cut(strconv.FormatFloat(f, 'e', -1, 64), "e")
		return mantissa + "e" + exponent[:1] + strings.TrimLeft(exponent[1:], "0")
	}
	return strconv.FormatFloat(f, 'f', -1, 64)
}

// jsonText writes a JSON value as JavaScript's JSON.stringify writes the value JSON.parse reads from it: no
// whitespace, keys in their order with the last of duplicate keys kept, numbers as doubles and strings escaped only
// where JSON requires it.
func jsonText(raw json.RawMessage) string {
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	var b strings.Builder
	if err := writeJSText(&b, dec); err != nil {
		return string(raw)
	}
	return b.String()
}

func writeJSText(b *strings.Builder, dec *json.Decoder) error {
	tok, err := dec.Token()
	if err != nil {
		return err
	}
	switch t := tok.(type) {
	case json.Delim:
		if t == '[' {
			b.WriteByte('[')
			for i := 0; dec.More(); i++ {
				if i > 0 {
					b.WriteByte(',')
				}
				if err := writeJSText(b, dec); err != nil {
					return err
				}
			}
			b.WriteByte(']')
			_, err := dec.Token()
			return err
		}
		var keys []string
		values := map[string]string{}
		for dec.More() {
			key, err := dec.Token()
			if err != nil {
				return err
			}
			var value strings.Builder
			if err := writeJSText(&value, dec); err != nil {
				return err
			}
			k := key.(string)
			if _, seen := values[k]; !seen {
				keys = append(keys, k)
			}
			values[k] = value.String()
		}
		b.WriteByte('{')
		for i, k := range keys {
			if i > 0 {
				b.WriteByte(',')
			}
			writeJSString(b, k)
			b.WriteByte(':')
			b.WriteString(values[k])
		}
		b.WriteByte('}')
		_, err := dec.Token()
		return err
	case string:
		writeJSString(b, t)
	case json.Number:
		f, err := strconv.ParseFloat(string(t), 64)
		if err != nil {
			return err
		}
		b.WriteString(jsNumber(f))
	case bool:
		b.WriteString(strconv.FormatBool(t))
	case nil:
		b.WriteString("null")
	default:
		return fmt.Errorf("claudesdk: unexpected JSON token %v", t)
	}
	return nil
}

func hexByte(c byte) string {
	const digits = "0123456789abcdef"
	return string([]byte{digits[c>>4], digits[c&0xf]})
}

func writeJSString(b *strings.Builder, s string) {
	b.WriteByte('"')
	for _, r := range s {
		switch {
		case r == '"' || r == '\\':
			b.WriteByte('\\')
			b.WriteRune(r)
		case r == '\b':
			b.WriteString("\\b")
		case r == '\f':
			b.WriteString("\\f")
		case r == '\n':
			b.WriteString("\\n")
		case r == '\r':
			b.WriteString("\\r")
		case r == '\t':
			b.WriteString("\\t")
		case r < 0x20:
			b.WriteString("\\u00")
			b.WriteString(hexByte(byte(r)))
		default:
			b.WriteRune(r)
		}
	}
	b.WriteByte('"')
}
