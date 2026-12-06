package fakeagent

import (
	"errors"
	"io/fs"
	"maps"
	"os"
	"path/filepath"

	"github.com/BurntSushi/toml"
)

func readCodexConfig(codexHome string) (map[string]any, error) {
	config := map[string]any{}
	if _, err := toml.DecodeFile(filepath.Join(codexHome, "config.toml"), &config); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	return config, nil
}

// readLayeredCodexConfig is what config/read answers for a folder: a trusted
// folder's own .codex/config.toml adds its MCP servers.
func readLayeredCodexConfig(codexHome, dir string) (map[string]any, error) {
	config, err := readCodexConfig(codexHome)
	if err != nil || codexFolderTrust(config, dir) != "trusted" {
		return config, err
	}
	var project struct {
		MCPServers map[string]any `toml:"mcp_servers"`
	}
	if _, err := toml.DecodeFile(filepath.Join(dir, ".codex", "config.toml"), &project); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	servers, _ := config["mcp_servers"].(map[string]any)
	if servers == nil {
		servers = map[string]any{}
	}
	maps.Copy(servers, project.MCPServers)
	config["mcp_servers"] = servers
	return config, nil
}

func codexFolderTrust(config map[string]any, dir string) string {
	projects, _ := config["projects"].(map[string]any)
	project, _ := projects[dir].(map[string]any)
	level, _ := project["trust_level"].(string)
	return level
}

func setCodexFolderTrust(codexHome, dir, level string) error {
	config, err := readCodexConfig(codexHome)
	if err != nil {
		return err
	}
	projects, _ := config["projects"].(map[string]any)
	if projects == nil {
		projects = map[string]any{}
		config["projects"] = projects
	}
	projects[dir] = map[string]any{"trust_level": level}
	return writeCodexConfig(codexHome, config)
}

func writeCodexConfig(codexHome string, config map[string]any) error {
	if err := os.MkdirAll(codexHome, 0o755); err != nil {
		return err
	}
	f, err := os.Create(filepath.Join(codexHome, "config.toml"))
	if err != nil {
		return err
	}
	defer f.Close()
	return toml.NewEncoder(f).Encode(config)
}
