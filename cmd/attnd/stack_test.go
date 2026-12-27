package main_test

import (
	"os"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMain(m *testing.M) {
	if pidPath := os.Getenv("ATTN_TEST_HOLD_DAEMON_LOCK"); pidPath != "" {
		holdDaemonLockForever(pidPath, os.Getenv("ATTN_TEST_DAEMON_LOCK_CONTENT"))
	}
	os.Exit(testworld.Main(m))
}

func labelled(name string) func(*protocol.SpawnSessionMessage) {
	return func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr(name) }
}
