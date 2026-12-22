package claudemod

import (
	"bytes"
	"embed"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/unixsock"
)

//go:embed all:mod
var embedded embed.FS

const socketName = "claude-mod.sock"

const (
	PollHoldTimer  stepclock.Name = "claude-mod-poll-hold"
	ReachTimer     stepclock.Name = "claude-mod-reach"
	AckTimer       stepclock.Name = "claude-mod-ack"
	FirstPollTimer stepclock.Name = "claude-mod-first-poll"
	GraceTimer     stepclock.Name = "claude-mod-grace"
)

// WaitingReceipt tags the step clock receipt that a mod's poll waits in the daemon with nothing to take.
func WaitingReceipt(instance string) string { return "claude-mod-waiting:" + instance }

// AwayReceipt tags the step clock receipt that a mod's poll ended, so the mod is away until it polls again.
func AwayReceipt(instance string) string { return "claude-mod-away:" + instance }

func Dir(dataDir string) string { return filepath.Join(dataDir, "claude-mod") }

func SocketDir(dataDir string) string { return unixsock.SocketDir(unixsock.ClaudeModSockets, dataDir) }

func SocketPath(dataDir string) string { return filepath.Join(SocketDir(dataDir), socketName) }

func Install(dir string) error {
	root, err := fs.Sub(embedded, "mod")
	if err != nil {
		return err
	}
	return fs.WalkDir(root, ".", func(path string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		want, err := fs.ReadFile(root, path)
		if err != nil {
			return err
		}
		target := filepath.Join(dir, filepath.FromSlash(path))
		if have, err := os.ReadFile(target); err == nil && bytes.Equal(have, want) {
			return nil
		}
		if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
			return err
		}
		return writeWhole(target, want)
	})
}

func writeWhole(target string, content []byte) error {
	staging, err := os.CreateTemp(filepath.Dir(target), ".install-*")
	if err != nil {
		return err
	}
	defer os.Remove(staging.Name())
	if _, err := staging.Write(content); err != nil {
		staging.Close()
		return fmt.Errorf("write %s: %w", target, err)
	}
	if err := staging.Close(); err != nil {
		return err
	}
	if err := os.Chmod(staging.Name(), 0o644); err != nil {
		return err
	}
	return os.Rename(staging.Name(), target)
}
