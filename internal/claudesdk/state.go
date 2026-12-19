package claudesdk

import (
	"bytes"
	"encoding/json"
	"fmt"
)

// State is everything the contract core remembers about one CLI process. It is a value: Step takes one and returns
// the next, and a caller keeps only the newest. Encode and DecodeState store it between steps.
type State struct{ d stateData }

type stateData struct {
	Schema int    `json:"schema"`
	Rev    uint64 `json:"rev"`
	Begun  bool   `json:"begun,omitzero"`
	Seed   uint64 `json:"seed,omitzero"`
	Minted uint64 `json:"minted,omitzero"`

	Startup      bool              `json:"startup,omitzero"`
	StringPrompt bool              `json:"string_prompt,omitzero"`
	WaitsForIdle bool              `json:"waits_for_idle,omitzero"`
	Calls        []pendingCall     `json:"calls,omitzero"`
	Asks         []pendingAsk      `json:"asks,omitzero"`
	Held         []json.RawMessage `json:"held,omitzero"`
	InputEnded   bool              `json:"input_ended,omitzero"`
	InputClosed  bool              `json:"input_closed,omitzero"`
	Ended        bool              `json:"ended,omitzero"`

	Spawn       spawnState       `json:"spawn,omitzero"`
	Settings    settingsState    `json:"settings,omitzero"`
	Sessions    sessionsState    `json:"sessions,omitzero"`
	Turns       turnsState       `json:"turns,omitzero"`
	Frames      framesState      `json:"frames,omitzero"`
	Kinds       kindsState       `json:"kinds,omitzero"`
	Context     contextState     `json:"context,omitzero"`
	Permissions permissionsState `json:"permissions,omitzero"`
	Hooks       hooksState       `json:"hooks,omitzero"`
	Control     controlState     `json:"control,omitzero"`
	Interrupt   interruptState   `json:"interrupt,omitzero"`
	Mcp         mcpState         `json:"mcp,omitzero"`
	Background  backgroundState  `json:"background,omitzero"`
	Errors      errorsState      `json:"errors,omitzero"`
	Lifecycle   lifecycleState   `json:"lifecycle,omitzero"`
}

// A pendingCall with Redeliver is reinitialize(): its answer's pending_permission_requests carry asks to deliver.
type pendingCall struct {
	ID        string `json:"id"`
	Ref       string `json:"ref"`
	Redeliver bool   `json:"redeliver,omitzero"`
}

type pendingAsk struct {
	ID      string          `json:"id"`
	Request json.RawMessage `json:"request"`
}

// StateError says a stored State cannot drive an agent: another schema, or a field this build does not know.
type StateError struct {
	Schema int
	Reason string
}

func (e *StateError) Error() string {
	return fmt.Sprintf("claudesdk: state schema %d: %s", e.Schema, e.Reason)
}

func (s State) Encode() []byte {
	b, err := json.Marshal(s.d)
	if err != nil {
		panic(fmt.Sprintf("claudesdk: encode state: %v", err))
	}
	return b
}

// DecodeState reads an encoded State, refusing an unknown schema or field so that an older build never drives an
// agent with state it would drop.
func DecodeState(b []byte) (State, error) {
	var head struct {
		Schema int `json:"schema"`
	}
	if err := json.Unmarshal(b, &head); err != nil {
		return State{}, &StateError{Reason: err.Error()}
	}
	if head.Schema != StateSchema {
		return State{}, &StateError{Schema: head.Schema, Reason: fmt.Sprintf("this build reads schema %d", StateSchema)}
	}
	dec := json.NewDecoder(bytes.NewReader(b))
	dec.DisallowUnknownFields()
	var d stateData
	if err := dec.Decode(&d); err != nil {
		return State{}, &StateError{Schema: head.Schema, Reason: err.Error()}
	}
	return State{d: d}, nil
}

// Rev changes whenever the state does, so a driver stores it only then.
func (s State) Rev() uint64 { return s.d.Rev }

// Ready says the CLI answered initialize and the caller's prompts go out.
func (s State) Ready() bool { return s.d.Control.Answered }

func (s State) RunOpen() bool { return s.d.Frames.Open }

// Due is the time of the next deadline, zero when there is none; the driver steps a Tick at or after it.
func (s State) Due() int64 {
	due := s.d.Frames.Due
	for _, c := range []int64{s.d.Lifecycle.Startup.Due, s.d.Interrupt.Due} {
		if c != 0 && (due == 0 || c < due) {
			due = c
		}
	}
	return due
}

func (s State) Tasks() []Task { return nil }

func (s State) Init() (InitializeResult, bool) {
	if !s.d.Control.Answered {
		return InitializeResult{}, false
	}
	return InitializeResult{Raw: s.d.Control.Answer}, true
}

func (s *State) touch() { s.d.Rev++ }
