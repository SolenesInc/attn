package claudesdk

import (
	"encoding/json"
	"strconv"
	"strings"
	"time"
)

type framesState struct {
	Open      bool            `json:"open,omitzero"`
	ByRunning bool            `json:"by_running,omitzero"`
	Prompted  bool            `json:"prompted,omitzero"`
	Results   int             `json:"results,omitzero"`
	Ended     int             `json:"ended,omitzero"`
	Result    json.RawMessage `json:"result,omitzero"`
	// Ceiling replaces RunCeiling when the CLI's environment sets RunCeilingEnv; zero is RunCeiling.
	Ceiling time.Duration `json:"ceiling,omitzero"`
	// Due is when the open run ends at the ceiling, on the driver's clock; zero while no result waits for idle.
	Due int64 `json:"due,omitzero"`
}

// RunCeiling is how long the SDK waits for idle after a run's result before it ends the run: 600,007.3 ms from the
// result to stdin end in frames/result-without-idle.
const RunCeiling = 600_000 * time.Millisecond

// RunCeilingEnv names the variable whose milliseconds replace RunCeiling: with 1000, stdin ended 1,003.0 to 1,007.9 ms
// after the result over 20 runs of frames/result-without-idle; with 3000, 3,005.1 to 3,006.1 ms over 3.
const RunCeilingEnv = "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS"

// RunEnd is what ended a run.
type RunEnd string

const (
	RunEndIdle    RunEnd = "idle"
	RunEndResult  RunEnd = "result"
	RunEndCeiling RunEnd = "ceiling"
	RunEndExit    RunEnd = "exit"
)

// SessionState is the state a session_state_changed frame reports.
type SessionState string

const (
	SessionRunning        SessionState = "running"
	SessionRequiresAction SessionState = "requires_action"
	SessionIdle           SessionState = "idle"
)

// SessionStateChanged is a system/session_state_changed frame. The CLI writes each one with HostOnly set, and the SDK
// consumes those; one without HostOnly the SDK yields too.
type SessionStateChanged struct {
	State     SessionState `json:"state"`
	HostOnly  bool         `json:"sdk_host_only"`
	SessionID string       `json:"session_id"`
	UUID      string       `json:"uuid"`
}

func runCeiling(env []string) time.Duration {
	for _, kv := range env {
		value, ok := strings.CutPrefix(kv, RunCeilingEnv+"=")
		if !ok {
			continue
		}
		if ms, err := strconv.ParseInt(value, 10, 64); err == nil && ms > 0 {
			return time.Duration(ms) * time.Millisecond
		}
	}
	return 0
}

func onSystemSessionStateChanged(s *State, m Message, to Effects) {
	var frame SessionStateChanged
	_ = json.Unmarshal(m.Raw, &frame)
	if !frame.HostOnly {
		s.yield(m, to)
	}
	switch frame.State {
	case SessionRunning:
		s.runOpened(true, to)
	case SessionIdle:
		if s.d.Frames.Open && s.d.Frames.Results > 0 {
			s.runEnded(RunEndIdle, s.runResult(), to)
		}
	}
}

func (s *State) runOpened(byRunning bool, to Effects) {
	if s.d.Frames.Open {
		return
	}
	self := !s.d.Frames.Prompted
	s.d.Frames.Open, s.d.Frames.ByRunning, s.d.Frames.Prompted = true, byRunning, false
	s.touch()
	to.RunOpened(RunOpened{Self: self})
}

// resulted yields a result and counts it toward the open run, which it ends when no running opened the run.
func (s *State) resulted(m Message, to Effects) {
	s.yield(m, to)
	var result struct {
		IsError              bool   `json:"is_error"`
		StartupFailureReason string `json:"startup_failure_reason"`
	}
	_ = json.Unmarshal(m.Raw, &result)
	s.d.Errors.ResultError = result.IsError
	s.d.Errors.StartupFailureReason = result.StartupFailureReason
	if !s.d.Frames.Open {
		s.runOpened(false, to)
	}
	s.d.Frames.Results++
	s.d.Frames.Result = m.Raw
	s.touch()
	if !s.d.Frames.ByRunning {
		s.runEnded(RunEndResult, &m, to)
		return
	}
	s.mayCloseInput(to)
}

func (s *State) runResult() *Message {
	if s.d.Frames.Result == nil {
		return nil
	}
	m, _ := readFrame(s.d.Frames.Result)
	return &m
}

// armCeiling starts the ceiling once a line at the given time left a run open with a result that waits for idle.
func (s *State) armCeiling(at int64) {
	f := &s.d.Frames
	if !f.Open || f.Results == 0 || f.Due != 0 {
		return
	}
	ceiling := f.Ceiling
	if ceiling == 0 {
		ceiling = RunCeiling
	}
	f.Due = at + int64(ceiling)
	s.touch()
}

// expire ends the open run at the ceiling when an event comes at or after it, before the event itself.
func (s *State) expire(at int64, to Effects) {
	if s.d.Frames.Due == 0 || at < s.d.Frames.Due {
		return
	}
	s.runEnded(RunEndCeiling, s.runResult(), to)
}

func (s *State) runEnded(by RunEnd, result *Message, to Effects) {
	s.d.Frames.Open, s.d.Frames.ByRunning = false, false
	s.d.Frames.Results, s.d.Frames.Result, s.d.Frames.Due = 0, nil, 0
	s.d.Frames.Ended++
	s.touch()
	to.RunEnded(RunEnded{By: by, Result: result})
	s.mayCloseInput(to)
}

// mayCloseInput ends stdin once the caller's input ended and the SDK would: a string prompt at its first result, a
// prompt stream at once, and with a canUseTool callback only once a run ended and no other is open. An ask the CLI
// sent is answered first, and a CLI that exited gets nothing.
func (s *State) mayCloseInput(to Effects) {
	if !s.d.InputEnded || s.d.InputClosed || s.d.Ended || len(s.d.Asks) > 0 || s.waitsForInitialize() {
		return
	}
	switch {
	case s.d.WaitsForIdle:
		if s.d.Frames.Open || s.d.Frames.Ended == 0 {
			return
		}
	case s.d.StringPrompt:
		if s.d.Frames.Results == 0 && s.d.Frames.Ended == 0 {
			return
		}
	}
	s.closeInput(to)
}
