package portdriver

import (
	"context"
	"encoding/json"
	"errors"
	"maps"
	"slices"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
)

// hooksCallbacks gives Options.Hooks one matcher group per scenario entry, with the events in the order the scenario
// files list them, which is sorted.
func hooksCallbacks(o *claudesdk.Options, cb sdkparity.Callbacks, d *driver) {
	if len(cb.Hooks) == 0 {
		return
	}
	var hooks claudesdk.Record[[]claudesdk.HookCallbackMatcher]
	for _, event := range slices.Sorted(maps.Keys(cb.Hooks)) {
		var groups []claudesdk.HookCallbackMatcher
		for _, h := range cb.Hooks[event] {
			g := claudesdk.HookCallbackMatcher{Hooks: []claudesdk.HookCallback{d.hookAnswer(event, h)}}
			if h.Matcher != "" {
				g.Matcher = claudesdk.Value(h.Matcher)
			}
			if h.OnFailure != "" {
				g.OnFailure = claudesdk.Value(h.OnFailure)
			}
			if h.Timeout != nil {
				g.Timeout = claudesdk.Value(float64(*h.Timeout))
			}
			groups = append(groups, g)
		}
		hooks = append(hooks, claudesdk.Field[[]claudesdk.HookCallbackMatcher]{Key: event, Value: groups})
	}
	o.Hooks = claudesdk.Value(hooks)
}

type hookCallLine struct {
	Callback string          `json:"callback"`
	Input    hookArguments   `json:"input"`
	Answer   json.RawMessage `json:"answer"`
}

type hookArguments struct {
	Input     claudesdk.HookInput   `json:"input"`
	ToolUseID claudesdk.Opt[string] `json:"toolUseID,omitzero"`
}

// hookAnswer is a callback that records each call and returns the scenario's answer, or throws its {"throw": …},
// once a resolve step releases its wait label.
func (d *driver) hookAnswer(event string, h sdkparity.HookAnswer) claudesdk.HookCallback {
	answer := h.Answer
	return func(ctx context.Context, input claudesdk.HookInput, toolUseID claudesdk.Opt[string]) (claudesdk.HookJSONOutput, error) {
		release := d.enter(ctx)
		aborted := d.watchAbort(ctx, event, hookArguments{input, toolUseID})
		defer aborted.stop()
		if err := d.Callback(ctx, event, h.Wait, release); err != nil {
			return nil, err
		}
		aborted.settle(ctx)
		d.record(&d.out.Callbacks, hookCallLine{Callback: event, Input: hookArguments{input, toolUseID}, Answer: answer})
		var thrown struct {
			Throw *string `json:"throw"`
		}
		if json.Unmarshal(answer, &thrown) == nil && thrown.Throw != nil {
			return nil, errors.New(*thrown.Throw)
		}
		return answer, nil
	}
}
