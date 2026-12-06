package daemon_test

import (
	"testing"
	"time"
)

func TestAWarningRaisedAgainOnEachRefreshIsShownOnce(t *testing.T) {
	t.Setenv("ATTN_MOCK_GH_URL", "")
	t.Setenv("ATTN_GITHUB_POLLING", "on")
	t.Setenv("PATH", ghWarningPath(t, ""))
	inBubble(t, func(t *testing.T, w *world) {
		w.advance(16 * time.Minute)
		missing := 0
		for _, warning := range w.App().Initial.Warnings {
			if warning.Code == "gh_not_installed" {
				missing++
			}
		}
		if missing != 1 {
			t.Fatalf("after three GitHub host refreshes the app shows %d gh_not_installed warnings, want 1", missing)
		}
	})
}
