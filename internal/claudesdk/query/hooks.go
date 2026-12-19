package query

import (
	"context"
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

func (q *Query) hookCallback() callback {
	byID := claudesdk.HookCallbacks(q.options)
	return func(ctx context.Context, input json.RawMessage) (json.RawMessage, error) {
		var call claudesdk.HookCall
		if err := json.Unmarshal(input, &call); err != nil {
			return nil, err
		}
		fn, ok := byID[call.CallbackID]
		if !ok {
			return nil, &claudesdk.UnknownHookCallbackError{CallbackID: call.CallbackID}
		}
		return fn(ctx, call.Input, call.ToolUseID)
	}
}
