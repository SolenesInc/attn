package claudesdk

import "encoding/json"

type BackgroundTasksRequest struct{}

func (BackgroundTasksRequest) Subtype() string { return "background_tasks" }

func callBackgroundTasks(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultBackgroundTasks(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}
