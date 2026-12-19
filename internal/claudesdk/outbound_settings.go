package claudesdk

import "encoding/json"

type ApplyFlagSettingsRequest struct{}

func (ApplyFlagSettingsRequest) Subtype() string { return "apply_flag_settings" }

type ReloadOutputStylesRequest struct{}

func (ReloadOutputStylesRequest) Subtype() string { return "reload_output_styles" }

type ReloadPluginsRequest struct{}

func (ReloadPluginsRequest) Subtype() string { return "reload_plugins" }

type ReloadSkillsRequest struct{}

func (ReloadSkillsRequest) Subtype() string { return "reload_skills" }

type UpdateSettingsRequest struct{}

func (UpdateSettingsRequest) Subtype() string { return "update_settings" }

func callApplyFlagSettings(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultApplyFlagSettings(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callReloadOutputStyles(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultReloadOutputStyles(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callReloadPlugins(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultReloadPlugins(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callReloadSkills(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultReloadSkills(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callUpdateSettings(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultUpdateSettings(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}
