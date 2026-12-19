package claudesdk

import (
	"encoding/json"
	"fmt"
)

// BackgroundTasksRequest moves running foreground tasks to the background: the one ToolUseID started, or every one
// when ToolUseID is absent.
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

// resultBackgroundTasks reads the CLI's answer: {"backgrounded": false} for a toolUseId that names no running
// foreground task (background/move-to-background), and {} after moving every task, which backgroundTasks() reports as
// true.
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
