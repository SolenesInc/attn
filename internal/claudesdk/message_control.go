package claudesdk

import "encoding/json"

// onSystemCommandsChanged keeps the pushed command list, which supportedCommands answers from then on.
func onSystemCommandsChanged(s *State, m Message, to Effects) {
	var frame struct {
		Commands json.RawMessage `json:"commands"`
	}
	if json.Unmarshal(m.Raw, &frame) == nil && frame.Commands != nil {
		s.d.Control.Commands = frame.Commands
		s.touch()
	}
	s.yield(m, to)
}
