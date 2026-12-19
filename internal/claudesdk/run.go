package claudesdk

import "encoding/json"

type framesState struct {
	Open      bool            `json:"open,omitzero"`
	ByRunning bool            `json:"by_running,omitzero"`
	Prompted  bool            `json:"prompted,omitzero"`
	Results   int             `json:"results,omitzero"`
	Ended     int             `json:"ended,omitzero"`
	Result    json.RawMessage `json:"result,omitzero"`
}

// RunEnd is what ended a run.
type RunEnd string

const (
	RunEndIdle   RunEnd = "idle"
	RunEndResult RunEnd = "result"
	RunEndExit   RunEnd = "exit"
)

func onSystemSessionStateChanged(s *State, m Message, to Effects) {
	var frame struct {
		State    string `json:"state"`
		HostOnly bool   `json:"sdk_host_only"`
	}
	_ = json.Unmarshal(m.Raw, &frame)
	if !frame.HostOnly {
		s.yield(m, to)
	}
	switch frame.State {
	case "running":
		s.runOpened(true, to)
	case "idle":
		if s.d.Frames.Open && s.d.Frames.Results > 0 {
			s.runEnded(RunEndIdle, &Message{Raw: s.d.Frames.Result, Type: "result"}, to)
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
		IsError bool `json:"is_error"`
	}
	_ = json.Unmarshal(m.Raw, &result)
	s.d.Errors.ResultError = result.IsError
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

func (s *State) runEnded(by RunEnd, result *Message, to Effects) {
	s.d.Frames.Open, s.d.Frames.ByRunning = false, false
	s.d.Frames.Results, s.d.Frames.Result = 0, nil
	s.d.Frames.Ended++
	s.touch()
	to.RunEnded(RunEnded{By: by, Result: result})
	s.mayCloseInput(to)
}

// mayCloseInput ends stdin once the caller's input ended and the SDK would: a string prompt at its first result, a
// prompt stream at once, and with a canUseTool callback only once the run ended.
func (s *State) mayCloseInput(to Effects) {
	if !s.d.InputEnded || s.d.InputClosed {
		return
	}
	switch {
	case s.d.WaitsForIdle:
		if s.d.Frames.Open {
			return
		}
	case s.d.StringPrompt:
		if s.d.Frames.Results == 0 && s.d.Frames.Ended == 0 {
			return
		}
	}
	s.closeInput(to)
}
