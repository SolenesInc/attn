package daemonctl

import (
	"maps"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/config"
)

var birthEnvNames = []string{"HOME", "USER", "LOGNAME", "SHELL", "PATH", "TMPDIR", "LANG", "SSH_AUTH_SOCK", "__CF_USER_TEXT_ENCODING", "DEBUG", "XDG_RUNTIME_DIR"}

var graphicalLoginEnvNames = []string{"DISPLAY", "XAUTHORITY"}

var startHandoffEnv = []string{readyFDEnv, harnessWSListenerFDEnv, harnessLifelineFDEnv, homeUnitEnv}

// BirthEnv is the environment a daemon starts with, whoever starts it: the variables a login session gets from the
// OS, without those naming the login session itself, the debug level, and attn's own variables except those attn
// sets for one session, terminal or start.
func BirthEnv(env []string) []string {
	byName := make(map[string]string, len(env))
	for _, entry := range env {
		if name, _, ok := strings.Cut(entry, "="); ok && bornWith(name) {
			byName[name] = entry
		}
	}
	names := slices.Sorted(maps.Keys(byName))
	kept := make([]string, 0, len(names))
	for _, name := range names {
		kept = append(kept, byName[name])
	}
	return kept
}

func bornWith(name string) bool {
	if strings.HasPrefix(name, "ATTN_") {
		return !slices.Contains(config.SessionScopedEnv, name) && !slices.Contains(startHandoffEnv, name)
	}
	if slices.Contains(birthEnvNames, name) || slices.Contains(graphicalLoginEnvNames, name) {
		return true
	}
	return strings.HasPrefix(name, "LC_") || isXDGBaseDirectory(name)
}

func isXDGBaseDirectory(name string) bool {
	return strings.HasPrefix(name, "XDG_") && (strings.HasSuffix(name, "_HOME") || strings.HasSuffix(name, "_DIRS"))
}
