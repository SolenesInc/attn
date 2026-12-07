package main_test

import (
	"os"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMain(m *testing.M) {
	if pidPath := os.Getenv("ATTN_TEST_HOLD_DAEMON_LOCK"); pidPath != "" {
		holdDaemonLockForever(pidPath, os.Getenv("ATTN_TEST_DAEMON_LOCK_CONTENT"))
	}
	if os.Getenv("ATTN_APP_STOP_HELPER_READY") != "" {
		config.ScopeTestEnvironment(os.Getenv("ATTN_DATA_DIR"))
		os.Exit(m.Run())
	}
	os.Exit(testworld.Main(m))
}

func labelled(name string) func(*protocol.SpawnSessionMessage) {
	return func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr(name) }
}
