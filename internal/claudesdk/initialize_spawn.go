package claudesdk

import "encoding/json"

type SystemPrompt = json.RawMessage

func initAppendSystemPrompt(o *Options) (any, bool) { return nil, false }

func initExcludeDynamicSections(o *Options) (any, bool) { return nil, false }

func initForwardSubagentText(o *Options) (any, bool) { return nil, false }

func initJsonSchema(o *Options) (any, bool) { return nil, false }

func initPromptSuggestions(o *Options) (any, bool) { return nil, false }

func initSystemPrompt(o *Options) (any, bool) {
	if _, ok := o.SystemPrompt.Get(); !ok {
		return []string{""}, true
	}
	return nil, false
}

func initSystemPromptSnapshot(o *Options) (any, bool) { return nil, false }

func initToolAliases(o *Options) (any, bool) { return nil, false }
