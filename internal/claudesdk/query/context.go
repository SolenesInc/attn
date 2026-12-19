package query

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

// GetContextUsage is the SDK's getContextUsage: the CLI's breakdown of its context window, as the CLI wrote it.
func (q *Query) GetContextUsage(opts claudesdk.GetContextUsageOptions) (json.RawMessage, error) {
	return q.Call("getContextUsage", opts)
}
