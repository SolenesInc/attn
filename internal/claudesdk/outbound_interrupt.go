package claudesdk

import "encoding/json"

type interruptState struct{}

type InterruptRequest struct{}

func (InterruptRequest) Subtype() string { return "interrupt" }

type StopTaskRequest struct{}

func (StopTaskRequest) Subtype() string { return "stop_task" }

func callInterrupt(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultInterrupt(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callStopTask(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultStopTask(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }
