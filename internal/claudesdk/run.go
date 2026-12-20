package claudesdk

import (
	"cmp"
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
	Ceiling   time.Duration   `json:"ceiling,omitzero"`
	NoCeiling bool            `json:"no_ceiling,omitzero"`
	Due       int64           `json:"due,omitzero"`
}

// RunCeiling is how long the SDK waits for idle after a run's result before it ends the run: 600,007.3 ms from the
// result to stdin end in frames/result-without-idle.
const RunCeiling = 600_000 * time.Millisecond

// RunCeilingEnv names the variable whose milliseconds replace RunCeiling: with 1000, stdin ended 1,003.0 to 1,007.9 ms
// after the result over 20 runs of frames/result-without-idle; with 3000, 3,005.1 to 3,006.1 ms over 3. With 0 there is
// no ceiling: frames/ceiling-zero answers an ask 605,000 ms after the result.
const RunCeilingEnv = "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS"

// RunEnd is what ended a run.
type RunEnd string

const (
	RunEndIdle    RunEnd = "idle"
	RunEndResult  RunEnd = "result"
	RunEndCeiling RunEnd = "ceiling"
	RunEndExit    RunEnd = "exit"
)

type SessionState string

const (
	SessionRunning        SessionState = "running"
	SessionRequiresAction SessionState = "requires_action"
	SessionIdle           SessionState = "idle"
)

type SessionStateChanged struct {
	State     SessionState `json:"state"`
	HostOnly  bool         `json:"sdk_host_only"`
	SessionID string       `json:"session_id"`
	UUID      string       `json:"uuid"`
}

func runCeiling(env []string) (ceiling time.Duration, none bool) {
	for _, kv := range env {
		value, ok := strings.CutPrefix(kv, RunCeilingEnv+"=")
		if !ok {
			continue
		}
		ms, err := strconv.ParseInt(value, 10, 64)
		switch {
		case err != nil || ms < 0:
		case ms == 0:
			return 0, true
		default:
			return time.Duration(ms) * time.Millisecond, false
		}
	}
	return 0, false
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

// moveCeiling starts the run-end ceiling again at a result or a running after the run's first result, and clears it
// at a requires_action or a main-thread assistant or stream_event (frames/ceiling-restarted-by-*,
// frames/ceiling-cleared-by-*, frames/ceiling-kept-by-subagent-assistant).
func (s *State) moveCeiling(m Message, at int64) {
	f := &s.d.Frames
	if !f.Open || f.Results == 0 {
		return
	}
	state := sessionState(m)
	switch {
	case m.Type == "result" || state == SessionRunning:
		f.Due = 0
		if !f.NoCeiling {
			f.Due = at + int64(cmp.Or(f.Ceiling, RunCeiling))
		}
	case state == SessionRequiresAction || mainThreadModelFrame(m):
		f.Due = 0
	default:
		return
	}
	s.touch()
}

func sessionState(m Message) SessionState {
	if m.Kind() != "system/session_state_changed" {
		return ""
	}
	var frame SessionStateChanged
	_ = json.Unmarshal(m.Raw, &frame)
	return frame.State
}

func mainThreadModelFrame(m Message) bool {
	if m.Type != "assistant" && m.Type != "stream_event" {
		return false
	}
	var frame struct {
		ParentToolUseID *string `json:"parent_tool_use_id"`
	}
	return json.Unmarshal(m.Raw, &frame) == nil && frame.ParentToolUseID == nil
}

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
