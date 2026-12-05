package headless

import (
	"errors"
	"fmt"
	"os"
	"strings"
	"sync/atomic"

	"github.com/victorarias/attn/internal/setting"
)

const EnvVar = "ATTN_HEADLESS_TASKS"

var ErrRefused = errors.New("headless tasks are off")

type Task string

const (
	TaskClassifier          Task = "classifier"
	TaskSessionTitle        Task = "session-title"
	TaskSessionActivity     Task = "session-activity"
	TaskAttentionSupervisor Task = "attention-supervisor"
	TaskSessionInstructions Task = "session-instructions"
	TaskPairedSender        Task = "paired-sender"
	TaskEditorRefine        Task = "editor-refine"
)

var storedOff atomic.Bool

func SetStoredEnabled(enabled bool) {
	storedOff.Store(!enabled)
}

func Enabled() bool {
	enabled, _ := resolve()
	return enabled
}

func Describe() string {
	enabled, source := resolve()
	if enabled {
		return "on"
	}
	return "off (" + source + ")"
}

func resolve() (enabled bool, source string) {
	if value, ok := ParseSwitch(os.Getenv(EnvVar)); ok {
		return value, EnvVar
	}
	if storedOff.Load() {
		return false, setting.HeadlessTasksEnabled.Key
	}
	return true, "default"
}

func Override() (raw string, ok bool) {
	raw = strings.TrimSpace(os.Getenv(EnvVar))
	if _, parsed := ParseSwitch(raw); !parsed {
		return "", false
	}
	return raw, true
}

func ParseSwitch(raw string) (value bool, ok bool) {
	switch strings.TrimSpace(strings.ToLower(raw)) {
	case "on", "1", "true", "yes", "enabled":
		return true, true
	case "off", "0", "false", "no", "disabled":
		return false, true
	}
	return false, false
}

func Refusal(caller string) error {
	return fmt.Errorf("headless task refused (%s): %w", caller, ErrRefused)
}
