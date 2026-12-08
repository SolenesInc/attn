package testworld

import (
	"path/filepath"
	"syscall"

	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/ptyhost"
)

// KillHarnessHosts kills every live harness host of the stack's daemon with SIGKILL, as a crash would.
func (s *Stack) KillHarnessHosts() {
	s.T.Helper()
	paths, _ := filepath.Glob(filepath.Join(s.Dir, "harness-hosts", "*", "hosts", "*.json"))
	killed := 0
	for _, path := range paths {
		entry, err := ptyhost.ReadHostRegistry(path)
		if err != nil || entry.HostPID <= 0 || !procreap.ProcessAlive(entry.HostPID) {
			continue
		}
		if err := syscall.Kill(entry.HostPID, syscall.SIGKILL); err != nil {
			s.T.Fatal(err)
		}
		killed++
	}
	if killed == 0 {
		s.T.Fatalf("no live harness host under %s", s.Dir)
	}
}
