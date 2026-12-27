package transcript

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"time"
)

func ResolveCodexRolloutPath(path string) string {
	path = codexUsageSourceIdentity(filepath.Clean(path))
	if _, err := os.Stat(path); errors.Is(err, fs.ErrNotExist) {
		if sessionsDir := codexSessionsRoot(path); sessionsDir != "" {
			return filepath.Join(filepath.Dir(sessionsDir), "archived_sessions", filepath.Base(path))
		}
	}
	return path
}

func codexSessionsRoot(path string) string {
	for dir := filepath.Dir(path); dir != filepath.Dir(dir); dir = filepath.Dir(dir) {
		if filepath.Base(dir) == "sessions" {
			return dir
		}
		if filepath.Base(dir) == "archived_sessions" {
			return filepath.Join(filepath.Dir(dir), "sessions")
		}
	}
	return ""
}

func codexUsageSourceIdentity(path string) string {
	if filepath.Base(filepath.Dir(path)) != "archived_sessions" {
		return path
	}
	date, err := codexRolloutDate(path)
	if err != nil {
		return path
	}
	return filepath.Join(filepath.Dir(filepath.Dir(path)), "sessions", date.Format("2006/01/02"), filepath.Base(path))
}

func codexRolloutDate(path string) (time.Time, error) {
	stamp, _, _ := strings.Cut(strings.TrimPrefix(filepath.Base(path), "rollout-"), "T")
	return time.Parse("2006-01-02", stamp)
}
