package claudesdk

import "encoding/json"

type settingsState struct{}

type (
	SdkPluginConfig = json.RawMessage
	SandboxSettings = json.RawMessage
	SettingsOption  = json.RawMessage
	Settings        = json.RawMessage
	SkillsOption    = json.RawMessage
)

func argvAgent(o *Options) []string { return nil }

func argvAllowedTools(o *Options) []string { return nil }

func argvSettingSources(o *Options) []string { return nil }

func argvInitializeFields(o *Options) []string { return nil }

func argvPluginDir(o *Options) []string { return nil }

func argvPluginDirNoMcp(o *Options) []string { return nil }

func argvManagedSettings(o *Options) []string { return nil }

func argvSettings(o *Options) []string { return nil }

func refuseSettings(o *Options) error { return nil }
