package claudesdk

import "encoding/json"

type ControlRequestFrame struct {
	RequestID string          `json:"request_id"`
	Type      string          `json:"type"`
	Request   json.RawMessage `json:"request"`
}

type ControlResponseFrame struct {
	Type     string          `json:"type"`
	Response json.RawMessage `json:"response"`
}

type ControlResponse struct {
	Subtype   string          `json:"subtype"`
	RequestID string          `json:"request_id"`
	Response  json.RawMessage `json:"response,omitempty"`
}

type ControlErrorResponse struct {
	Subtype   string `json:"subtype"`
	RequestID string `json:"request_id"`
	Error     string `json:"error"`
	Code      string `json:"error_code,omitempty"`
}

func onControlRequest(s *State, m Message, to Effects) { s.inbound(m, to) }

func onControlResponse(s *State, m Message, to Effects) { s.matchResponse(m, to) }

func onKeepAlive(s *State, m Message, to Effects) {}

func onTranscriptMirror(s *State, m Message, to Effects) {}
