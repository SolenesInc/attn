package claudesdk

import (
	"encoding/json"
	"fmt"
)

type GetContextUsageOptions struct {
	Detail Opt[string] `json:"detail,omitzero"`
}

type GetContextUsageRequest struct {
	Detail Opt[string] `json:"detail,omitzero"`
}

func (GetContextUsageRequest) Subtype() string { return "get_context_usage" }

func callGetContextUsage(s *State, ref string, args []json.RawMessage, to Effects) error {
	var req GetContextUsageRequest
	if len(args) > 0 {
		if err := json.Unmarshal(args[0], &req); err != nil {
			return fmt.Errorf("claudesdk: getContextUsage options: %w", err)
		}
	}
	s.call(Call{Ref: ref, Request: req}, to)
	return nil
}

func resultGetContextUsage(response json.RawMessage) (json.RawMessage, error) { return response, nil }
