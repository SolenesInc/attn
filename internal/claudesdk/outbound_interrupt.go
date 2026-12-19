package claudesdk

import (
	"encoding/json"
	"fmt"
	"time"
)

// interruptState is an interrupt made before the initialize answer while nothing holds the CLI's input: the SDK
// writes it a moment later, so a close() right after it drops it (interrupt/before-close-at-start), while one left
// alone goes out before the answer (interrupt/before-answer). Line waits until Due or the next event that is not a
// close or an abort. Start is when the initialize request went out, which the delay counts from.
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
	if s.waitsForInitialize() || s.d.Interrupt.Line != nil {
		s.d.Held = append(s.d.Held, controlRequest(id, body))
	} else {
		s.d.Interrupt.Line, s.d.Interrupt.Due = controlRequest(id, body), s.d.Interrupt.Start+int64(InterruptWriteDelay)
	}
	s.touch()
	return nil
}

// writeInterrupt writes an interrupt waiting to go out once its delay passed or another event came, and drops it on
// a close or an abort; its call then rejects with ErrClosed when the CLI exits.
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
