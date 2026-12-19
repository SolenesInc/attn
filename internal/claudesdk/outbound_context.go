package claudesdk

import (
	"encoding/json"
	"fmt"
)

// GetContextUsageOptions is getContextUsage's argument. Detail is "full" or "summary"; absent, the CLI counts in
// full.
type GetContextUsageOptions struct {
	Detail Opt[string] `json:"detail,omitzero"`
}

// GetContextUsageRequest asks the CLI how its context window is used, by category.
type GetContextUsageRequest struct {
	Detail Opt[string] `json:"detail,omitzero"`
}

func (GetContextUsageRequest) Subtype() string { return "get_context_usage" }

// callGetContextUsage writes the request at once, before the initialize answer too: the CLI answers it after that
// answer (context/get-context-usage).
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
