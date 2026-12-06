package daemon_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
)

func awaitHeldReviews(t *testing.T, held <-chan struct{}, what string) {
	t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	select {
	case <-held:
	case <-guard.C:
		t.Fatalf("%s never asked GitHub for reviews within fakeagent.HangGuard=%s", what, fakeagent.HangGuard)
	}
}
