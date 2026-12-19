package claudesdk

import "encoding/json"

// ControlRequestFrame is a control_request line, from either side: Request is the request body with its subtype.
type ControlRequestFrame struct {
	RequestID string          `json:"request_id"`
	Type      string          `json:"type"`
	Request   json.RawMessage `json:"request"`
}

// ControlResponseFrame is a control_response line, from either side. Its Response is a ControlResponse or a
// ControlErrorResponse, told apart by their subtype.
type ControlResponseFrame struct {
	Type     string          `json:"type"`
	Response json.RawMessage `json:"response"`
}

// ControlResponse answers the control request named RequestID with Response. The CLI adds its pending asks to the
// answer to initialize; the SDK neither writes them nor hands them to its caller.
type ControlResponse struct {
	Subtype   string          `json:"subtype"`
	RequestID string          `json:"request_id"`
	Response  json.RawMessage `json:"response"`
}

// ControlErrorResponse refuses the control request named RequestID.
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
