package claudesdk

import (
	"encoding/json"
	"fmt"
)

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
