package claudesdk

import "encoding/json"

type GetContextUsageRequest struct{}

func (GetContextUsageRequest) Subtype() string { return "get_context_usage" }

func callGetContextUsage(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultGetContextUsage(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}
