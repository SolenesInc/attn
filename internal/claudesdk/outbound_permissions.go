package claudesdk

import (
	"encoding/json"
	"fmt"
	"slices"
)

type PermissionMode string

const (
	PermissionModeDefault           PermissionMode = "default"
	PermissionModeAcceptEdits       PermissionMode = "acceptEdits"
	PermissionModeBypassPermissions PermissionMode = "bypassPermissions"
	PermissionModePlan              PermissionMode = "plan"
	PermissionModeDontAsk           PermissionMode = "dontAsk"
	PermissionModeAuto              PermissionMode = "auto"
)

var permissionModes = []PermissionMode{
	PermissionModeDefault, PermissionModeAcceptEdits, PermissionModeBypassPermissions,
	PermissionModePlan, PermissionModeDontAsk, PermissionModeAuto,
}

type SetPermissionModeRequest struct {
	Mode PermissionMode `json:"mode"`
}

func (SetPermissionModeRequest) Subtype() string { return "set_permission_mode" }

// SetPermissionModeResponse is what setPermissionMode resolves with: the mode now in effect.
type SetPermissionModeResponse struct {
	Mode PermissionMode `json:"mode"`
}

func callSetPermissionMode(s *State, ref string, args []json.RawMessage, to Effects) error {
	if len(args) != 1 {
		return fmt.Errorf("claudesdk: setPermissionMode takes one mode, not %d arguments", len(args))
	}
	var mode PermissionMode
	if err := json.Unmarshal(args[0], &mode); err != nil {
		return fmt.Errorf("claudesdk: setPermissionMode takes a mode: %w", err)
	}
	s.call(Call{Ref: ref, Request: SetPermissionModeRequest{Mode: mode}}, to)
	return nil
}

// resultSetPermissionMode is the CLI's mode as {mode}, or null, the TypeScript undefined, when the answer names no
// PermissionMode.
func resultSetPermissionMode(response json.RawMessage) (json.RawMessage, error) {
	var answer struct {
		Mode json.RawMessage `json:"mode"`
	}
	_ = json.Unmarshal(response, &answer)
	mode := PermissionMode(jsonString(answer.Mode))
	if !slices.Contains(permissionModes, mode) {
		return json.RawMessage("null"), nil
	}
	return json.Marshal(SetPermissionModeResponse{Mode: mode})
}
