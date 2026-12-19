package claudesdk

import (
	"encoding/json"
	"slices"
)

type controlState struct {
	Answered bool            `json:"answered,omitzero"`
	Answer   json.RawMessage `json:"answer,omitzero"`
	Commands json.RawMessage `json:"commands,omitzero"`
	Reads    []string        `json:"reads,omitzero"`
	Request  json.RawMessage `json:"request,omitzero"`
}

// InitializeResult is the CLI's answer to initialize, as the CLI wrote it.
type InitializeResult struct{ Raw json.RawMessage }

func (r InitializeResult) MarshalJSON() ([]byte, error) { return marshalRaw(r.Raw) }

func (r *InitializeResult) UnmarshalJSON(b []byte) error { return unmarshalRaw(&r.Raw, b) }

// TooOldError refuses a CLI older than the oldest attn drives.
type TooOldError struct{ Found, Floor string }

func (e *TooOldError) Error() string {
	return "Claude Code " + e.Found + " is older than " + e.Floor + ", the oldest that attn drives. Run claude update."
}

func (s *State) initialized(res Resolve, to Effects) {
	reads := s.takeReads()
	if res.Err != nil {
		for _, ref := range reads {
			to.Resolve(Resolve{Ref: ref, Err: res.Err})
		}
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
	for _, ref := range reads {
		to.Resolve(Resolve{Ref: ref, Value: res.Value})
	}
}

// readAnswer answers a method that reads the initialize answer: at once once the CLI answered, else when it does.
// A waiting read sits among the pending calls under the initialize request's id, so the CLI's exit answers it with
// ErrClosed as it answers every call.
func (s *State) readAnswer(ref string, to Effects) {
	if s.d.Control.Answered {
		to.Resolve(Resolve{Ref: ref, Value: s.d.Control.Answer})
		return
	}
	for _, c := range s.d.Calls {
		if c.Ref == InitializeRef {
			s.d.Calls = append(s.d.Calls, pendingCall{ID: c.ID, Ref: ref})
			s.d.Control.Reads = append(s.d.Control.Reads, ref)
			s.touch()
			return
		}
	}
	to.Resolve(Resolve{Ref: ref, Err: ErrClosed})
}

func (s *State) takeReads() []string {
	reads := s.d.Control.Reads
	if len(reads) == 0 {
		return nil
	}
	s.d.Control.Reads = nil
	var kept []pendingCall
	for _, c := range s.d.Calls {
		if !slices.Contains(reads, c.Ref) {
			kept = append(kept, c)
		}
	}
	s.d.Calls = kept
	s.touch()
	return reads
}

func marshalRaw(raw json.RawMessage) ([]byte, error) {
	if raw == nil {
		return []byte("null"), nil
	}
	return raw, nil
}

func unmarshalRaw(into *json.RawMessage, b []byte) error {
	*into = append(json.RawMessage(nil), b...)
	return nil
}
