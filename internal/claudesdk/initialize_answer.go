package claudesdk

import (
	"encoding/json"
	"slices"
)

// controlState is the initialize exchange: Holds says the SDK writes nothing more until the CLI answers, as it does
// when initialize carries mcpServers (lifecycle/mcp-servers-unconfirmed) or settings (settings/settings-by-initialize)
// but not plugins (settings/plugins-by-argv-and-initialize).
type controlState struct {
	Holds    bool            `json:"holds,omitzero"`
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
	s.stopStartupClock()
	reads := s.takeReads()
	if res.Err != nil {
		for _, ref := range reads {
			to.Resolve(Resolve{Ref: ref, Err: res.Err})
		}
		return
	}
	if s.d.Mcp.SentServers && !serversApplied(res.Value) {
		s.refuse(&McpServersNotAppliedError{}, true, reads, to)
		return
	}
	if s.d.Settings.SentSettings && !settingsApplied(res.Value) {
		s.refuse(&SettingsNotAppliedError{}, false, reads, to)
		return
	}
	if s.d.Hooks.Block && !hooksApplied(res.Value) {
		s.refuse(&HooksNotAppliedError{}, false, reads, to)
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
	s.mayCloseInput(to)
}

// McpServersNotAppliedError refuses a session whose CLI answered initialize without mcp_servers_applied: true for the
// mcpServers it carried; the SDK throws it as a TelemetrySafeError (lifecycle/mcp-servers-unconfirmed).
type McpServersNotAppliedError struct{}

func (*McpServersNotAppliedError) Error() string {
	return "claudesdk: Claude Code did not confirm it applied the mcpServers sent in initialize"
}

func (*McpServersNotAppliedError) Kind() ErrorKind { return ErrorKind{Name: "TelemetrySafeError"} }

func serversApplied(answer json.RawMessage) bool {
	var a struct {
		Applied bool `json:"mcp_servers_applied"`
	}
	return json.Unmarshal(answer, &a) == nil && a.Applied
}

// refuse ends the query at once with nothing held written, so the caller's lines never reach a CLI that runs without
// what initialize carried, and ends stdin. With stop the driver also stops the CLI at once, as the SDK does when the
// CLI did not apply the mcpServers (lifecycle/mcp-servers-unconfirmed-stubborn-cli).
func (s *State) refuse(err error, stop bool, reads []string, to Effects) {
	calls := s.d.Calls
	s.d.Calls, s.d.Held, s.d.Ended = nil, nil, true
	s.touch()
	for _, ref := range reads {
		to.Resolve(Resolve{Ref: ref, Err: err})
	}
	for _, c := range calls {
		to.Resolve(Resolve{Ref: c.Ref, Err: err})
	}
	s.closeInput(to)
	to.Ended(Ended{Err: err, Stop: stop})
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
