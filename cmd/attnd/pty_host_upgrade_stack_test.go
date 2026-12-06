package main_test

import (
	"path/filepath"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyworker"
	"github.com/victorarias/attn/internal/testworld"
)

func sharedHostOf(t *testing.T, dataDir, terminal string) int {
	t.Helper()
	paths, _ := filepath.Glob(filepath.Join(dataDir, "pty-hosts", "*", "registry", terminal+".json"))
	if len(paths) != 1 {
		t.Fatalf("shared host registry entries for %s: %v, want one", terminal, paths)
	}
	entry, err := ptyworker.ReadRegistry(paths[0])
	if err != nil {
		t.Fatal(err)
	}
	if syscall.Kill(entry.WorkerPID, 0) != nil {
		t.Fatalf("the host recorded for %s (pid %d) is not running", terminal, entry.WorkerPID)
	}
	return entry.WorkerPID
}

func initialSession(t *testing.T, app *testworld.Peer, id string) protocol.Session {
	t.Helper()
	for _, x := range app.Initial.Sessions {
		if string(x.ID) == id {
			return x
		}
	}
	t.Fatalf("session %s is missing from the initial state", id)
	return protocol.Session{}
}
