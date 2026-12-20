package faultpoint

import (
	"bufio"
	"fmt"
	"net"
	"os"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
)

const EnvSocket = "ATTN_FAULT_SOCK"

const (
	DatabaseCommits       = "database-commits"
	SessionDirectoryReads = "session-directory-reads"
)

var names = []string{DatabaseCommits, SessionDirectoryReads}

type faults struct {
	mu  sync.Mutex
	set map[string]bool
}

var process atomic.Pointer[faults]

// Connect dials the socket EnvSocket names and takes the variable out of the environment, so no child inherits it.
func Connect() error {
	socket := os.Getenv(EnvSocket)
	if socket == "" {
		return nil
	}
	_ = os.Unsetenv(EnvSocket)
	conn, err := net.Dial("unix", socket)
	if err != nil {
		return fmt.Errorf("faultpoint connect %s: %w", socket, err)
	}
	f := &faults{set: map[string]bool{}}
	process.Store(f)
	go f.serve(conn)
	return nil
}

func On(name string) bool {
	f := process.Load()
	if f == nil {
		return false
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.set[name]
}

func (f *faults) serve(conn net.Conn) {
	defer conn.Close()
	lines := bufio.NewScanner(conn)
	for lines.Scan() {
		command, name, _ := strings.Cut(lines.Text(), " ")
		if command != "set" && command != "clear" || !slices.Contains(names, name) {
			_, _ = fmt.Fprintf(conn, "unknown %s\n", lines.Text())
			continue
		}
		f.mu.Lock()
		f.set[name] = command == "set"
		f.mu.Unlock()
		if _, err := fmt.Fprintf(conn, "%s %s\n", command, name); err != nil {
			return
		}
	}
}
