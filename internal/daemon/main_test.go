package daemon_test

import (
	"os"
	"testing"

	"github.com/victorarias/attn/internal/testworld"
)

func TestMain(m *testing.M) {
	os.Exit(testworld.Main(m,
		"ATTN_PTY_HOST_BINARY=",
		"ATTN_PTY_SKIP_STARTUP_PROBE=1",
		"ATTN_CLIENT_TOKEN=daemon-test-client-token",
		"ATTN_MOCK_GH_URL=http://127.0.0.1:1",
		"ATTN_MOCK_GH_TOKEN=",
	))
}
