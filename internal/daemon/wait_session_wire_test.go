package daemon_test

import (
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func TestWaitUntilAsksTheAgentToWaitOnItsSeedUntilThatTime(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app := w.App()
		claude := w.bubbleClaude(t, app, "shop")
		until := time.Now().Add(2 * time.Hour)

		app.Send(protocol.WaitSessionMessage{Cmd: protocol.CmdWaitSession, SessionID: protocol.SessionID(claude.id), Until: until})
		w.advance(time.Second)
		synctest.Wait()

		prompts := claude.prompts()
		if want := `seed_wait({seed: "<seed>", at: "` + until.Format(time.RFC3339) + `"`; len(prompts) != 1 || !strings.Contains(prompts[0], want) {
			t.Fatalf("the agent took %q, want one request to run %q", prompts, want)
		}
	})
}
