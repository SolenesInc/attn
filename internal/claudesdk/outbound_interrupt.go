package claudesdk

import (
	"encoding/json"
	"fmt"
	"time"
)

type interruptState struct {
	Start int64           `json:"start,omitzero"`
	Line  json.RawMessage `json:"line,omitzero"`
	Due   int64           `json:"due,omitzero"`
}

// InterruptWriteDelay is how long an interrupt made before the initialize answer waits before it is written. The
// reference wrote it 0.74 ms after initialize in interrupt/before-answer, and its close() in the same JavaScript turn
// dropped it in interrupt/before-close-at-start; the CLI answered initialize 89 to 161 ms after it started in the
// interrupt recordings, so 10 ms still lands before the answer and leaves a driver's close() room to come first.
const InterruptWriteDelay = 10 * time.Millisecond

type InterruptOptions struct {
	CancelQueued bool `json:"cancelQueued,omitzero"`
}

type InterruptRequest struct {
	CancelQueued bool `json:"cancel_queued,omitzero"`
}

func (InterruptRequest) Subtype() string { return "interrupt" }

type StopTaskRequest struct {
	TaskID string `json:"task_id"`
}

func (StopTaskRequest) Subtype() string { return "stop_task" }

func callInterrupt(s *State, ref string, args []json.RawMessage, to Effects) error {
	var options InterruptOptions
	if len(args) > 0 {
		if err := json.Unmarshal(args[0], &options); err != nil {
			return fmt.Errorf("claudesdk: interrupt takes an options object: %w", err)
		}
	}
	request := InterruptRequest(options)
	if s.d.Control.Answered {
		s.call(Call{Ref: ref, Request: request}, to)
		return nil
	}
	body, err := requestBody(request)
	if err != nil {
		return err
	}
	id := s.mint()
	s.d.Calls = append(s.d.Calls, pendingCall{ID: id, Ref: ref})
	if s.waitsForInitialize() || s.d.Interrupt.Line != nil {
		s.d.Held = append(s.d.Held, controlRequest(id, body))
	} else {
		s.d.Interrupt.Line, s.d.Interrupt.Due = controlRequest(id, body), s.d.Interrupt.Start+int64(InterruptWriteDelay)
	}
	s.touch()
	return nil
}

func (s *State) writeInterrupt(ev Event, to Effects) {
	line := s.d.Interrupt.Line
	if line == nil {
		return
	}
	switch ev.(type) {
	case Close, Abort:
	case Tick:
		if ev.when() < s.d.Interrupt.Due {
			return
		}
		s.write(to, line)
	default:
		s.write(to, line)
	}
	s.d.Interrupt.Line, s.d.Interrupt.Due = nil, 0
	s.touch()
}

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

func resultStopTask(json.RawMessage) (json.RawMessage, error) { return nil, nil }
