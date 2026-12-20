package claude

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/launchenv"
)

var folderModesClaudeIgnores = []string{"auto", "bypassPermissions"}

// SettingsNameAMode says whether a settings file Claude Code reads for a session in dir names the permission mode the
// session starts in. Receipt: Claude Code 2.1.353 on the fake API reads permissions.defaultMode from
// $CLAUDE_CONFIG_DIR/settings.json, or ~/.claude/settings.json without it, and from dir's .claude/settings.json and
// .claude/settings.local.json, not a parent's; it ignores auto and bypassPermissions in dir's files (seed s-wamere).
func SettingsNameAMode(env []string, dir string) bool {
	if dir != "" {
		for _, name := range []string{"settings.json", "settings.local.json"} {
			if mode := defaultModeIn(filepath.Join(dir, ".claude", name)); mode != "" && !slices.Contains(folderModesClaudeIgnores, mode) {
				return true
			}
		}
	}
	user := userSettingsPath(env)
	return user != "" && defaultModeIn(user) != ""
}

func userSettingsPath(env []string) string {
	if dir := strings.TrimSpace(launchenv.Lookup(env, "CLAUDE_CONFIG_DIR")); dir != "" {
		return filepath.Join(dir, "settings.json")
	}
	if home := launchenv.Lookup(env, "HOME"); home != "" {
		return filepath.Join(home, ".claude", "settings.json")
	}
	return ""
}

func defaultModeIn(path string) string {
	raw, err := os.ReadFile(path)
	if err != nil {
		return ""
	}
	var settings struct {
		Permissions struct {
			DefaultMode string `json:"defaultMode"`
		} `json:"permissions"`
	}
	if json.Unmarshal(raw, &settings) != nil {
		return ""
	}
	return settings.Permissions.DefaultMode
}
