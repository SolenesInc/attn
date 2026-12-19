package claudesdk

import "encoding/json"

type controlState struct {
	Answered bool            `json:"answered,omitzero"`
	Answer   json.RawMessage `json:"answer,omitzero"`
}

// InitializeResult is the CLI's answer to initialize.
type InitializeResult struct{ Raw json.RawMessage }

// TooOldError refuses a CLI older than the oldest attn drives.
type TooOldError struct{ Found, Floor string }

func (e *TooOldError) Error() string {
	return "Claude Code " + e.Found + " is older than " + e.Floor + ", the oldest that attn drives. Run claude update."
}

func (s *State) initialized(res Resolve, to Effects) {
	if res.Err != nil {
		return
	}
	s.d.Control.Answered = true
	s.d.Control.Answer = res.Value
	held := s.d.Held
	s.d.Held = nil
	s.touch()
	for _, line := range held {
		s.write(to, line)
	}
}
