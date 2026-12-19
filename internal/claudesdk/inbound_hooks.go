package claudesdk

import "encoding/json"

type hooksState struct{}

func decodeHookCallback(request json.RawMessage) (InboundRequest, error) { return nil, ErrNotPorted }
