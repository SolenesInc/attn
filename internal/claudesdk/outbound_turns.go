package claudesdk

import "encoding/json"

func callStreamInput(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultStreamInput(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }
