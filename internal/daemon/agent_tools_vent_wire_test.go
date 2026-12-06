package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

type twoProfileTools struct {
	w           *world
	side        protocol.Profile
	here, there string
	mine        agentToolsCaller
	theirs      agentToolsCaller
}

func newTwoProfileTools(t *testing.T, settings ...string) twoProfileTools {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	for _, key := range settings {
		setSetting(t, app, key, "true")
	}
	side := createProfile(app, "Side")
	here := w.Spawn(app, fakeagent.Claude, w.Path("here"))
	w.Launched(here)
	sideApp := w.AppOn(side.ID)
	there := w.Spawn(sideApp, fakeagent.Claude, w.Path("there"))
	w.Launched(there)
	return twoProfileTools{
		w: w, side: side, here: here, there: there,
		mine:   agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(here))},
		theirs: agentToolsCaller{w: w, bearer: terminalCredential(t, w, sideApp.Terminal(there))},
	}
}

func TestAnAgentCannotWithdrawAVentOfAnotherProfile(t *testing.T) {
	p := newTwoProfileTools(t, "analytics.enabled")
	var vented protocol.Vent
	structuredAs(t, p.theirs.mustCall(t, "vent", map[string]any{"about": "attn", "text": "the side profile's vent"}), &vented)
	if err := p.w.Client().WithdrawVent(protocol.SessionID(p.here), vented.ID); err == nil {
		t.Errorf("vent withdraw of the side profile's vent through run_command succeeded")
	}
	if refused := p.mine.mustCall(t, "vent_withdraw", map[string]any{"vent": vented.ID}); !refused.IsError {
		t.Errorf("vent_withdraw of the side profile's vent through /mcp answered %s, want a refusal", resultText(refused))
	}
}
