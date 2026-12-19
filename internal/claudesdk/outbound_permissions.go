package claudesdk

import "encoding/json"

type SetPermissionModeRequest struct{}

func (SetPermissionModeRequest) Subtype() string { return "set_permission_mode" }

func callSetPermissionMode(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSetPermissionMode(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}
