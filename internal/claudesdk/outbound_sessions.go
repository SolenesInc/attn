package claudesdk

import "encoding/json"

type RewindFilesRequest struct{}

func (RewindFilesRequest) Subtype() string { return "rewind_files" }

func callRewindFiles(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultRewindFiles(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }
