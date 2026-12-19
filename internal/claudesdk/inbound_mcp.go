package claudesdk

import (
	"context"
	"encoding/json"
)

type mcpState struct{}

type (
	OnElicitation func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)
	OnUserDialog  func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)
)

func decodeElicitation(request json.RawMessage) (InboundRequest, error) { return nil, ErrNotPorted }

func decodeMcpMessage(request json.RawMessage) (InboundRequest, error) { return nil, ErrNotPorted }

func decodeRequestUserDialog(request json.RawMessage) (InboundRequest, error) {
	return nil, ErrNotPorted
}
