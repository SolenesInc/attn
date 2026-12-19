package portdriver

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"sync"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
)

// permissionsCallbacks answers canUseTool from the scenario: each call takes the first unused entry whose tool
// matches, and the callbacks channel records the call with its answer, or an abort when the signal fires first.
func permissionsCallbacks(o *claudesdk.Options, cb sdkparity.Callbacks, d *driver) {
	if len(cb.CanUseTool) == 0 {
		return
	}
	entries := &toolAnswers{entries: cb.CanUseTool, used: make([]bool, len(cb.CanUseTool))}
	o.CanUseTool = func(ctx context.Context, toolName string, input json.RawMessage, options claudesdk.ToolPermissionOptions) (*claudesdk.PermissionResult, error) {
		args := claudesdk.CanUseToolArgs{ToolName: toolName, Input: input, Options: options}
		entry, ok := entries.take(toolName)
		if !ok {
			return nil, fmt.Errorf("the scenario has no canUseTool answer left for %s", toolName)
		}
		if entry.Wait != "" {
			return nil, fmt.Errorf("canUseTool waits on %q, which the port's driver cannot resolve yet", entry.Wait)
		}
		aborted := context.AfterFunc(ctx, func() {
			d.record(&d.out.Callbacks, callbackAbort{Callback: "canUseTool", Event: "abort", Input: args})
		})
		defer aborted()
		answer := withInput(entry.Answer, input)
		d.record(&d.out.Callbacks, callbackAnswer{Callback: "canUseTool", Input: args, Answer: answer})
		return permissionResult(answer)
	}
}

type toolAnswers struct {
	mu      sync.Mutex
	entries []sdkparity.ToolAnswer
	used    []bool
}

func (t *toolAnswers) take(tool string) (sdkparity.ToolAnswer, bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	for i, e := range t.entries {
		if !t.used[i] && (e.Tool == "" || e.Tool == tool) {
			t.used[i] = true
			return e, true
		}
	}
	return sdkparity.ToolAnswer{}, false
}

type callbackAnswer struct {
	Callback string          `json:"callback"`
	Input    any             `json:"input"`
	Answer   json.RawMessage `json:"answer"`
}

type callbackAbort struct {
	Callback string `json:"callback"`
	Event    string `json:"event"`
	Input    any    `json:"input"`
}

// withInput is a scenario's answer with each "$input" string replaced by the tool's input.
func withInput(answer, input json.RawMessage) json.RawMessage {
	var v any
	if err := json.Unmarshal(answer, &v); err != nil {
		return answer
	}
	var in any
	_ = json.Unmarshal(input, &in)
	out, _ := json.Marshal(replaceInput(v, in))
	return out
}

func replaceInput(v, input any) any {
	switch t := v.(type) {
	case string:
		if t == "$input" {
			return input
		}
	case map[string]any:
		for k, e := range t {
			t[k] = replaceInput(e, input)
		}
	case []any:
		for i, e := range t {
			t[i] = replaceInput(e, input)
		}
	}
	return v
}

// permissionResult reads a scenario's answer: null for no answer, {"throw": message} for a callback that throws,
// else the result it returns.
func permissionResult(answer json.RawMessage) (*claudesdk.PermissionResult, error) {
	var throw struct {
		Throw *string `json:"throw"`
	}
	if json.Unmarshal(answer, &throw) == nil && throw.Throw != nil {
		return nil, errors.New(*throw.Throw)
	}
	var result *claudesdk.PermissionResult
	if err := json.Unmarshal(answer, &result); err != nil {
		return nil, fmt.Errorf("a canUseTool answer: %w", err)
	}
	return result, nil
}
