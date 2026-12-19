package query

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

func (q *Query) GetContextUsage(opts claudesdk.GetContextUsageOptions) (json.RawMessage, error) {
	return q.Call("getContextUsage", opts)
}
