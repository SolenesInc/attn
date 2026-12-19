package claudesdk

import (
	"context"
	"encoding/json"
)

type permissionsState struct{}

type CanUseTool func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)

func decodeCanUseTool(request json.RawMessage) (InboundRequest, error) { return nil, ErrNotPorted }
