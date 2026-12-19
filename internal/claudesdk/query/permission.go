package query

import (
	"context"
	"encoding/json"
	"errors"

	"github.com/victorarias/attn/internal/claudesdk"
)

var errNoCanUseTool = errors.New("claudesdk: canUseTool callback is not provided")

func (q *Query) canUseTool() callback {
	can := q.options.CanUseTool
	return func(ctx context.Context, input json.RawMessage) (json.RawMessage, error) {
		if can == nil {
			return nil, errNoCanUseTool
		}
		var args claudesdk.CanUseToolArgs
		if err := json.Unmarshal(input, &args); err != nil {
			return nil, err
		}
		result, err := can(ctx, args.ToolName, args.Input, args.Options)
		if err != nil {
			return nil, err
		}
		if result == nil {
			return json.RawMessage("null"), nil
		}
		return json.Marshal(result)
	}
}

// SetPermissionMode changes the session's permission mode and returns the mode now in effect, nil when the CLI's
// answer names no PermissionMode.
func (q *Query) SetPermissionMode(mode claudesdk.PermissionMode) (*claudesdk.SetPermissionModeResponse, error) {
	raw, err := q.Call("setPermissionMode", mode)
	if err != nil {
		return nil, err
	}
	var answer *claudesdk.SetPermissionModeResponse
	if err := json.Unmarshal(raw, &answer); err != nil {
		return nil, err
	}
	return answer, nil
}
