package toolhome

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/config"
)

const (
	EnvVar        = "ATTN_TOOL_HOME"
	ScratchEnvVar = "ATTN_SCRATCH_TOOL_HOME"
)

func Dir() (string, error) {
	if override := strings.TrimSpace(os.Getenv(EnvVar)); override != "" {
		return filepath.Clean(override), nil
	}
	if Scratch() {
		return filepath.Join(config.DataDir(), "tool-home"), nil
	}
	if testing.Testing() {
		panic("toolhome: ATTN_TOOL_HOME is not set under go test — tests must never resolve real HOME " +
			"through tool-dotfile paths (~/.claude, ~/.codex, ~/.agents). " +
			"Set ATTN_TOOL_HOME to a temp dir (os.Setenv in a package TestMain, or t.Setenv(toolhome.EnvVar, t.TempDir()) per-test). " +
			"Never redirect HOME to work around this.")
	}
	return os.UserHomeDir()
}

func Scratch() bool { return os.Getenv(ScratchEnvVar) == "1" }
