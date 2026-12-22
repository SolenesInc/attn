package claudemod

import (
	"embed"
	"io/fs"
	"path/filepath"

	"github.com/victorarias/attn/internal/embedfiles"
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
	return embedfiles.Install(dir, root, 0o644)
}
