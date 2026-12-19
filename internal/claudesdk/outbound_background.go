package claudesdk

import (
	"encoding/json"
	"fmt"
)

type BackgroundTasksRequest struct {
	ToolUseID Opt[string] `json:"tool_use_id,omitzero"`
}

func (BackgroundTasksRequest) Subtype() string { return "background_tasks" }

func callBackgroundTasks(s *State, ref string, args []json.RawMessage, to Effects) error {
	var r BackgroundTasksRequest
	if len(args) > 0 {
		var id *string
		if err := json.Unmarshal(args[0], &id); err != nil {
			return fmt.Errorf("claudesdk: backgroundTasks: toolUseId: %w", err)
		}
		if id != nil {
			r.ToolUseID = Value(*id)
		}
	}
	s.call(Call{Ref: ref, Request: r}, to)
	return nil
}

func resultBackgroundTasks(response json.RawMessage) (json.RawMessage, error) {
	var r struct {
		Backgrounded *bool `json:"backgrounded"`
	}
	if len(response) > 0 {
		if err := json.Unmarshal(response, &r); err != nil {
			return nil, err
		}
	}
	return json.Marshal(r.Backgrounded == nil || *r.Backgrounded)
}
