package claudesdk

import (
	"bytes"
	"encoding/json"
)

// SystemPrompt is Options.systemPrompt. A string, a list of blocks and a custom prompt hold Prompt; the claude_code
// preset holds Preset and what it appends.
type SystemPrompt struct {
	Type                   string
	Prompt                 []string
	Preset                 string
	Append                 Opt[string]
	ExcludeDynamicSections Opt[bool]
	Snapshot               Opt[bool]
}

const (
	SystemPromptCustom = "custom"
	SystemPromptPreset = "preset"
)

// SystemPromptDynamicBoundary, as a block of its own, ends the part of a block list that every session shares.
const SystemPromptDynamicBoundary = "__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__"

func (p SystemPrompt) MarshalJSON() ([]byte, error) {
	if p.Type == "" {
		return json.Marshal(p.Prompt)
	}
	return json.Marshal(systemPromptObject{
		Type: p.Type, Prompt: p.Prompt, Preset: p.Preset, Append: p.Append,
		ExcludeDynamicSections: p.ExcludeDynamicSections, Snapshot: p.Snapshot,
	})
}

func (p *SystemPrompt) UnmarshalJSON(b []byte) error {
	b = bytes.TrimSpace(b)
	if len(b) > 0 && b[0] != '{' {
		blocks, err := promptBlocks(b)
		*p = SystemPrompt{Prompt: blocks}
		return err
	}
	var object struct {
		systemPromptObject
		Prompt json.RawMessage `json:"prompt"`
	}
	if err := json.Unmarshal(b, &object); err != nil {
		return err
	}
	*p = SystemPrompt{
		Type: object.Type, Preset: object.Preset, Append: object.Append,
		ExcludeDynamicSections: object.ExcludeDynamicSections, Snapshot: object.Snapshot,
	}
	if len(object.Prompt) == 0 {
		return nil
	}
	var err error
	p.Prompt, err = promptBlocks(object.Prompt)
	return err
}

type systemPromptObject struct {
	Type                   string      `json:"type"`
	Prompt                 []string    `json:"prompt,omitempty"`
	Preset                 string      `json:"preset,omitempty"`
	Append                 Opt[string] `json:"append,omitzero"`
	ExcludeDynamicSections Opt[bool]   `json:"excludeDynamicSections,omitzero"`
	Snapshot               Opt[bool]   `json:"snapshot,omitzero"`
}

func promptBlocks(b []byte) ([]string, error) {
	var text string
	if json.Unmarshal(b, &text) == nil {
		return []string{text}, nil
	}
	var blocks []string
	err := json.Unmarshal(b, &blocks)
	return blocks, err
}

func (o *Options) systemPromptPreset() (SystemPrompt, bool) {
	p, ok := o.SystemPrompt.Get()
	return p, ok && p.Type == SystemPromptPreset
}

func initAppendSystemPrompt(o *Options) (any, bool) {
	p, ok := o.systemPromptPreset()
	if !ok {
		return nil, false
	}
	return p.Append.Get()
}

func initExcludeDynamicSections(o *Options) (any, bool) {
	p, ok := o.systemPromptPreset()
	if !ok {
		return nil, false
	}
	return p.ExcludeDynamicSections.Get()
}

func initForwardSubagentText(o *Options) (any, bool) { return o.ForwardSubagentText.Get() }

func initJsonSchema(o *Options) (any, bool) {
	format, ok := o.OutputFormat.Get()
	if !ok || format.Type != OutputFormatJSONSchema || len(format.Schema) == 0 {
		return nil, false
	}
	return format.Schema, true
}

func initPromptSuggestions(o *Options) (any, bool) { return o.PromptSuggestions.Get() }

func initSystemPrompt(o *Options) (any, bool) {
	p, ok := o.SystemPrompt.Get()
	switch {
	case !ok:
		return []string{""}, true
	case p.Type == SystemPromptPreset:
		return nil, false
	}
	return p.Prompt, true
}

func initSystemPromptSnapshot(o *Options) (any, bool) {
	p, ok := o.SystemPrompt.Get()
	if !ok || p.Type == "" {
		return nil, false
	}
	return p.Snapshot.Get()
}

func initToolAliases(o *Options) (any, bool) { return o.ToolAliases.Get() }
