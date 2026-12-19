package claudesdk

import (
	"encoding/json"
	"fmt"
)

// callStreamInput writes the messages it is given, if any, then ends the CLI's input as the SDK does once
// streamInput's iterable ends, even while the query's own prompt stream is still open, and resolves to nothing
// (turns/stream-input-call).
func callStreamInput(s *State, ref string, args []json.RawMessage, to Effects) error {
	if len(args) > 0 {
		var messages []json.RawMessage
		if err := json.Unmarshal(args[0], &messages); err != nil {
			return fmt.Errorf("claudesdk: streamInput takes a list of user messages: %w", err)
		}
		for _, m := range messages {
			switch write, err := CheckStreamItem(UserMessage{Raw: m}); {
			case err != nil:
				to.Resolve(Resolve{Ref: ref, Err: err})
				return nil
			case write:
				s.send(Send{Message: UserMessage{Raw: m}}, to)
			}
		}
	}
	s.endInput(to)
	to.Resolve(Resolve{Ref: ref})
	return nil
}

func resultStreamInput(json.RawMessage) (json.RawMessage, error) { return nil, nil }
