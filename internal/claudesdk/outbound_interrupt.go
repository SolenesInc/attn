package claudesdk

import (
	"encoding/json"
	"fmt"
)

type interruptState struct{}

// InterruptRequest is the request interrupt() sends. The SDK never sets cancel_queued, because interrupt() takes no
// argument.
type InterruptRequest struct{}

func (InterruptRequest) Subtype() string { return "interrupt" }

// StopTaskRequest is the request stopTask() sends for one task.
type StopTaskRequest struct {
	TaskID string `json:"task_id"`
}

func (StopTaskRequest) Subtype() string { return "stop_task" }

// callInterrupt writes the interrupt at once once the CLI answered initialize, and before that holds it with the
// prompts that wait for the answer: an interrupt made at session start and then closed reaches no CLI, and rejects
// with ErrClosed when the CLI exits (interrupt/before-close-at-start).
func callInterrupt(s *State, ref string, args []json.RawMessage, to Effects) error {
	if s.d.Control.Answered {
		s.call(Call{Ref: ref, Request: InterruptRequest{}}, to)
		return nil
	}
	body, err := requestBody(InterruptRequest{})
	if err != nil {
		return err
	}
	id := s.mint()
	s.d.Calls = append(s.d.Calls, pendingCall{ID: id, Ref: ref})
	s.d.Held = append(s.d.Held, controlRequest(id, body))
	s.touch()
	return nil
}

// resultInterrupt hands back the CLI's receipt as it wrote it, such as {"still_queued": []}.
func resultInterrupt(response json.RawMessage) (json.RawMessage, error) { return response, nil }

func callStopTask(s *State, ref string, args []json.RawMessage, to Effects) error {
	var taskID string
	if len(args) > 0 {
		if err := json.Unmarshal(args[0], &taskID); err != nil {
			return fmt.Errorf("claudesdk: stopTask takes a task id string: %w", err)
		}
	}
	s.call(Call{Ref: ref, Request: StopTaskRequest{TaskID: taskID}}, to)
	return nil
}

// resultStopTask resolves stopTask() with nothing once the CLI answers, also for an id it does not know.
func resultStopTask(json.RawMessage) (json.RawMessage, error) { return nil, nil }
