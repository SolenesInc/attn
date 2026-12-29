package faultpoint

import (
	"sync"
	"sync/atomic"
)

const EnvSocket = "ATTN_FAULT_SOCK"

const (
	DatabaseCommits       = "database-commits"
	SessionDirectoryReads = "session-directory-reads"
	NotebookEngineClock   = "notebook-engine-clock"
)

type faults struct {
	mu  sync.Mutex
	set map[string]bool
}

var process atomic.Pointer[faults]

func On(name string) bool {
	f := process.Load()
	if f == nil {
		return false
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.set[name]
}
