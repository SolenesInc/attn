package daemon_test

import (
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func crewDayInBubble(t *testing.T, w *world, settings map[string]string) (*testworld.Peer, *bubbleClaude) {
	t.Helper()
	writeCrewCharter(t, w, "trellis")
	w.restart()
	app, cli := w.App(), w.Client()
	for key, value := range settings {
		setSetting(t, app, key, value)
	}
	day := w.bootBubbleClaude(t, string(startCrew(t, cli, "trellis", "").SessionID))
	day.reply("Ready. <!-- attn:state=idle -->")
	return app, day
}

func pastedContaining(term *testworld.Terminal, text string) int {
	count := 0
	for _, pasted := range term.Pasted() {
		if strings.Contains(pasted, text) {
			count++
		}
	}
	return count
}

func TestMailStartsResumeAfterTheMailStartWindow(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		writeCrewCharter(t, w, "trellis")
		w.restart()
		app, cli := w.App(), w.Client()
		giveImportedMemberAHarness(t, cli, "trellis")
		setSetting(t, app, "crew.mail_start_limit", "1")
		setSetting(t, app, "crew.mail_start_window_seconds", "3600")
		registerSessions(t, w, cli, "sender")
		first := sendAgentMessage(t, cli, "sender", "trellis", "the build broke")
		if first.TargetSessionID == "" || !strings.Contains(first.Detail, "started Trellis") {
			t.Fatalf("first wake=%+v", first)
		}
		w.terminal(string(first.TargetSessionID)).Exit(0)
		w.advance(30 * time.Minute)
		inside := sendAgentMessage(t, cli, "sender", "trellis", "the build broke again")
		if inside.Status != protocol.AgentMsgStatusQueued || !strings.Contains(inside.Detail, "crew.mail_start_limit=1") {
			t.Fatalf("inside limit window=%+v", inside)
		}
		if binding := crewRosterMember(t, cli, "trellis").BindingSession; binding != nil {
			t.Fatalf("limit woke %s", *binding)
		}
		w.advance(31 * time.Minute)
		fresh := sendAgentMessage(t, cli, "sender", "trellis", "the build broke a third time")
		if fresh.TargetSessionID == "" || !strings.Contains(fresh.Detail, "started Trellis") {
			t.Fatalf("after limit window=%+v", fresh)
		}
	})
}
