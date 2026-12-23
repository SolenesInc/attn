package daemon_test

import (
	"fmt"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAFullDeliveryHistoryRefusesNewInputAndStillAnswersRetries(t *testing.T) {
	const capacity = 65_536
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app := w.App()
		agent := w.terminalClaude(t, app, "shop")
		agent.term.OnSubmit(nil)
		send := func(id string) {
			app.Send(protocol.SessionAnnotationsSubmitMessage{Cmd: protocol.CmdSessionAnnotationsSubmit, SessionID: protocol.SessionID(agent.id), RequestID: id, Text: "Use blue for the banner"})
		}
		answer := func(mark int, id string) protocol.SessionAnnotationsSubmitResultMessage {
			t.Helper()
			return testworld.AwaitSince(app, mark, protocol.EventSessionAnnotationsSubmitResult, func(result protocol.SessionAnnotationsSubmitResultMessage) bool { return result.RequestID == id })
		}
		submit := func(id string) protocol.SessionAnnotationsSubmitResultMessage {
			t.Helper()
			mark := app.EventCount()
			send(id)
			return answer(mark, id)
		}
		const unanswered = 256
		for first := 0; first < capacity; first += unanswered {
			mark := app.EventCount()
			for n := first; n < first+unanswered; n++ {
				send(fmt.Sprint(n))
			}
			for n := first; n < first+unanswered; n++ {
				if result := answer(mark, fmt.Sprint(n)); !result.Success {
					t.Fatalf("delivery %d refused before the limit: %+v", n, result)
				}
			}
		}
		result := submit("over-budget")
		if result.Success || result.Status != "error" {
			t.Fatalf("new delivery at capacity = %+v, want a visible refusal", result)
		}
		for _, detail := range []string{agent.id, fmt.Sprintf("max_placed_deliveries=%d", capacity), fmt.Sprintf("asked for %d", capacity+1)} {
			if !strings.Contains(protocol.Deref(result.Error), detail) {
				t.Errorf("refusal %q omits %q", protocol.Deref(result.Error), detail)
			}
		}
		for _, id := range []string{"0", fmt.Sprint(capacity - 1)} {
			if result := submit(id); !result.Success || result.Status != "delivered" {
				t.Fatalf("retry at capacity = %+v, want its original receipt", result)
			}
		}
		submitted := agent.term.Submitted()
		if len(submitted) != capacity {
			t.Fatalf("submitted %d prompts, want %d distinct accepted deliveries", len(submitted), capacity)
		}
		if submitted[0] != "Use blue for the banner" || submitted[capacity-1] != "Use blue for the banner" {
			t.Fatalf("delivered prompts %q … %q, want the annotation text", submitted[0], submitted[capacity-1])
		}
		t.Logf("%d distinct IDs placed; new ID refused with %q; oldest and newest retries placed no extra input", capacity, protocol.Deref(result.Error))
	})
}
