package harness

import "context"

type PluginDriver struct {
	Plugin       string
	Agent        ID
	DisplayName  string
	Logo         Logo
	Capabilities map[string]bool
	SkillDirs    func(lookupEnv func(string) string, homeDir string) ([]string, error)
}

type PluginHost interface {
	Drivers() []PluginDriver
	Driver(agent ID) (PluginDriver, bool)
	Health(plugin string) (status, detail string, connected bool)
	Call(ctx context.Context, plugin, method string, params, result any) error
}
