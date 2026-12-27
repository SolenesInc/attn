package selfupdate

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"
)

const (
	BuildTimeoutEnv = "ATTN_UPDATE_BUILD_TIMEOUT"
	StepTimeoutEnv  = "ATTN_UPDATE_STEP_TIMEOUT"
)

func RestartMarkerPath(dataDir string) string { return filepath.Join(dataDir, "update-restarting") }

func RestartMarkerText(dataDir string, now time.Time) string {
	path := RestartMarkerPath(dataDir)
	reason, err := os.ReadFile(path)
	if err != nil {
		return ""
	}
	info, err := os.Stat(path)
	if err != nil {
		return ""
	}
	return fmt.Sprintf("%s (restart began %s ago); try again in a moment", strings.TrimSpace(string(reason)), now.Sub(info.ModTime()).Round(time.Second))
}
