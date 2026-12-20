package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
)

func inBubbleAnsweringHeadlessTasks(t *testing.T, agents []fakeagent.Harness, script func(t *testing.T, w *world)) {
	t.Helper()
	prepared := prepareWorld(t, agents...)
	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	inBubbleWithFakeTerminals(t, prepared, script)
}
