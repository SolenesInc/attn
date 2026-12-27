package testworld

import (
	"fmt"
	"path/filepath"
	"syscall"

	"github.com/victorarias/attn/internal/ptyworker"
)

func (s *Stack) SignalTerminalProcess(session string, signal syscall.Signal) {
	s.T.Helper()
	terminal := s.Terminal(session)
	path, err := s.registryPath(terminal)
	if err != nil {
		s.T.Fatal(err)
	}
	entry, err := ptyworker.ReadRegistry(path)
	if err != nil {
		s.T.Fatal(err)
	}
	if entry.ChildPID <= 0 {
		s.T.Fatalf("terminal %s has no child PID", terminal)
	}
	if err := syscall.Kill(entry.ChildPID, signal); err != nil {
		s.T.Fatalf("signal process %d of terminal %s: %v", entry.ChildPID, terminal, err)
	}
}

func (s *Stack) registryPath(terminal string) (string, error) {
	var paths []string
	for _, root := range []string{"workers", "pty-hosts"} {
		found, err := filepath.Glob(filepath.Join(s.Dir, root, "*", "registry", terminal+".json"))
		if err != nil {
			return "", err
		}
		paths = append(paths, found...)
	}
	if len(paths) != 1 {
		return "", fmt.Errorf("terminal %s has registry entries %v; want one", terminal, paths)
	}
	return paths[0], nil
}
