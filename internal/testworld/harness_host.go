package testworld

import (
	"path/filepath"
	"syscall"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/ptyhost"
)

// KillHarnessHosts kills every live harness host of the stack's daemon with SIGKILL, as a crash would.
func (s *Stack) KillHarnessHosts() {
	s.T.Helper()
	s.killHosts("harness-hosts")
}

// KillTerminalHosts ends every terminal host of the stack, also one that holds no terminal.
func (s *Stack) KillTerminalHosts() {
	s.T.Helper()
	for _, pid := range s.killHosts("pty-hosts") {
		if exited, err := procwait.Exited(pid, fakeagent.HangGuard); err != nil || !exited {
			s.T.Fatalf("terminal host %d survived SIGKILL for %s: %v", pid, fakeagent.HangGuard, err)
		}
	}
}

func (s *Stack) killHosts(root string) (killed []int) {
	s.T.Helper()
	paths, _ := filepath.Glob(filepath.Join(s.Dir, root, "*", "hosts", "*.json"))
	for _, path := range paths {
		entry, err := ptyhost.ReadHostRegistry(path)
		if err != nil || entry.HostPID <= 0 || !procreap.ProcessAlive(entry.HostPID) {
			continue
		}
		if err := syscall.Kill(entry.HostPID, syscall.SIGKILL); err != nil {
			s.T.Fatal(err)
		}
		killed = append(killed, entry.HostPID)
	}
	if len(killed) == 0 {
		s.T.Fatalf("no live host under %s", filepath.Join(s.Dir, root))
	}
	return killed
}
