package ptybackend

import (
	"context"
	"os"
	"path/filepath"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/procwait"
)

func pidExists(pid int) bool {
	if pid <= 0 {
		return false
	}
	return syscall.Kill(pid, 0) == nil
}

func waitForPIDsGone(timeout time.Duration, pids ...int) bool {
	for _, pid := range pids {
		if pid <= 0 {
			continue
		}
		if exited, err := procwait.Exited(pid, timeout); err != nil || !exited {
			return false
		}
	}
	return true
}

func awaitSharedHostRemoval(t *testing.T, backend *WorkerBackend, id harness.TerminalID, cwd string) {
	t.Helper()
	if err := backend.Spawn(context.Background(), SpawnOptions{ID: id, CWD: cwd, Agent: "removal-probe", Cols: 80, Rows: 24, AgentArgv: []string{"/bin/cat"}}); err != nil {
		t.Fatalf("spawn that waits for the removal to finish: %v", err)
	}
}

func kittyPayloadFile(t *testing.T, payload string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "payload")
	if err := os.WriteFile(path, []byte(payload), 0o600); err != nil {
		t.Fatalf("write payload: %v", err)
	}
	return path
}
