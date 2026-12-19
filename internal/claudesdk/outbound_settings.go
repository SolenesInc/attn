package claudesdk

import (
	"encoding/json"
	"fmt"
)

type ApplyFlagSettingsRequest struct {
	Settings json.RawMessage `json:"settings"`
}

func (ApplyFlagSettingsRequest) Subtype() string { return "apply_flag_settings" }

type ReloadOutputStylesRequest struct{}

func (ReloadOutputStylesRequest) Subtype() string { return "reload_output_styles" }

type ReloadPluginsRequest struct {
	HoldOnCacheImpact Opt[bool]              `json:"hold_on_cache_impact,omitzero"`
	AddPlugins        Opt[[]SdkPluginConfig] `json:"add_plugins,omitzero"`
	RefuseIfBusy      Opt[bool]              `json:"refuse_if_busy,omitzero"`
}

func (ReloadPluginsRequest) Subtype() string { return "reload_plugins" }

type ReloadSkillsRequest struct{}

func (ReloadSkillsRequest) Subtype() string { return "reload_skills" }

type UpdateSettingsRequest struct {
	Source   string          `json:"source"`
	Settings json.RawMessage `json:"settings"`
}

func (UpdateSettingsRequest) Subtype() string { return "update_settings" }

// ReloadPluginsOptions is the argument of reloadPlugins.
type ReloadPluginsOptions struct {
	HoldOnCacheImpact Opt[bool]              `json:"holdOnCacheImpact,omitzero"`
	AddPlugins        Opt[[]SdkPluginConfig] `json:"addPlugins,omitzero"`
	RefuseIfBusy      Opt[bool]              `json:"refuseIfBusy,omitzero"`
}

// The answers of the reload methods, which each method hands back as the CLI wrote them.
type (
	ReloadOutputStylesResponse = json.RawMessage
	ReloadPluginsResponse      = json.RawMessage
	ReloadSkillsResponse       = json.RawMessage
)

func callApplyFlagSettings(s *State, ref string, args []json.RawMessage, to Effects) error {
	settings := settingsArgument(args, 0)
	if settings == nil {
		return fmt.Errorf("claudesdk: applyFlagSettings takes a settings object")
	}
	s.call(Call{Ref: ref, Request: ApplyFlagSettingsRequest{Settings: settings}}, to)
	return nil
}

func resultApplyFlagSettings(json.RawMessage) (json.RawMessage, error) { return nil, nil }

func callReloadOutputStyles(s *State, ref string, args []json.RawMessage, to Effects) error {
	s.call(Call{Ref: ref, Request: ReloadOutputStylesRequest{}}, to)
	return nil
}

func resultReloadOutputStyles(response json.RawMessage) (json.RawMessage, error) {
	return response, nil
}

func callReloadPlugins(s *State, ref string, args []json.RawMessage, to Effects) error {
	var o ReloadPluginsOptions
	if raw := settingsArgument(args, 0); raw != nil {
		if err := json.Unmarshal(raw, &o); err != nil {
			return fmt.Errorf("claudesdk: reloadPlugins options: %w", err)
		}
	}
	s.call(Call{Ref: ref, Request: ReloadPluginsRequest(o)}, to)
	return nil
}

func resultReloadPlugins(response json.RawMessage) (json.RawMessage, error) { return response, nil }

func callReloadSkills(s *State, ref string, args []json.RawMessage, to Effects) error {
	s.call(Call{Ref: ref, Request: ReloadSkillsRequest{}}, to)
	return nil
}

func resultReloadSkills(response json.RawMessage) (json.RawMessage, error) { return response, nil }

func callUpdateSettings(s *State, ref string, args []json.RawMessage, to Effects) error {
	var source string
	settings := settingsArgument(args, 1)
	if err := json.Unmarshal(settingsArgument(args, 0), &source); err != nil || settings == nil {
		return fmt.Errorf("claudesdk: updateSettings takes a source and a settings object")
	}
	s.call(Call{Ref: ref, Request: UpdateSettingsRequest{Source: source, Settings: settings}}, to)
	return nil
}

func resultUpdateSettings(json.RawMessage) (json.RawMessage, error) { return nil, nil }

// settingsArgument is the i-th argument of a method call, nil when the caller left it out or passed undefined or null.
func settingsArgument(args []json.RawMessage, i int) json.RawMessage {
	if i >= len(args) || string(args[i]) == "null" {
		return nil
	}
	return args[i]
}
