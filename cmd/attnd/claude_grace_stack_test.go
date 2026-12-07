//go:build realclaude

package main_test

import (
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const usersWordsGrace = 5 * time.Minute

func annotated(t *testing.T, app *testworld.Peer, session, words string) {
	t.Helper()
	app.Send(protocol.SessionAnnotationsSubmitMessage{Cmd: protocol.CmdSessionAnnotationsSubmit, RequestID: words, SessionID: protocol.SessionID(session), Text: words})
	if taken := testworld.Await(app, protocol.EventSessionAnnotationsSubmitResult, func(r protocol.SessionAnnotationsSubmitResultMessage) bool {
		return r.RequestID == words
	}); taken.Status != "delivered" {
		t.Fatalf("the annotation %q was answered %+v, want it delivered", words, taken)
	}
}

func TestTheUsersWordsRealClaudesModHoldsReachItTypedOnceItsTurnRunsFiveMinutes(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, toolRunning := realClaudeRunningAToolTypedBy(t, typedByAnAgent)
	defer toolRunning.Close()
	configDir := filepath.Join(s.Dir, "toolhome", ".claude")

	const captured, held, later = "check the rounding", "then the totals", "and attach the receipts"
	s.AwaitArmed(claudemod.GraceTimer)
	capture := quickCapture(t, app, recipient, captured)
	annotated(t, app, recipient, held)
	app.AwaitScreen(recipient, "types your words once the turn has run 5 min")

	mark := model.Mark()
	advanceWhileTheModPolls(s, usersWordsGrace)
	testworld.Await(app, protocol.EventQuickCaptureUnread, func(m protocol.QuickCaptureUnreadMessage) bool { return m.CaptureID == capture })
	testworld.Await(app, protocol.EventQuickCaptureRead, func(m protocol.QuickCaptureReadMessage) bool { return m.CaptureID == capture })
	annotated(t, app, recipient, later)

	if err := toolRunning.Close(); err != nil {
		t.Fatal(err)
	}
	for _, words := range []string{captured, held, later} {
		model.AwaitPromptSince(t, mark, words)
		if row := awaitClaudeRow(t, configDir, claudeMidTurnRows, words); row.Origin.Kind != "human" {
			t.Errorf("Claude took %q into the running turn with origin %+v, want it typed, as the user's", words, row.Origin)
		}
	}
	for _, words := range []string{captured, held, later} {
		typed := 0
		for _, row := range claudeMidTurnRows(t, configDir) {
			if strings.Contains(row.Text, words) {
				typed++
			}
		}
		if typed != 1 {
			t.Errorf("Claude took %q into the running turn %d times, want once", words, typed)
		}
	}
}

func TestAClaudeTurnRunningWhenTheDaemonRestartsCountsItsFiveMinutesAgainFromItsModsReconnect(t *testing.T) {
	m, app := newHomeMod(t, func(*testworld.Stack) {})
	m.workingOn(t, app, "write the essay")
	m.home.AwaitArmed(claudemod.GraceTimer)
	annotated(t, app, m.session, "check the rounding")
	m.modEvent(t, fakeagent.ModEventHeld, "check the rounding")
	advanceWhileTheModPolls(m.home, usersWordsGrace-time.Minute)

	m.home.Stop()
	m.home.Start()
	app = m.home.App()
	m.home.AwaitTimer(claudemod.GraceTimer)
	advanceWhileTheModPolls(m.home, usersWordsGrace-time.Minute)
	const probe = "probe-a-minute-before-the-second-count-ends"
	app.TypeLine(m.session, probe)
	if got := m.run.Prompted(); got != probe {
		t.Fatalf("4 minutes after its mod reconnected the agent took %q before %q, want the annotation still held: the turn counts again from the reconnect", got, probe)
	}

	advanceWhileTheModPolls(m.home, time.Minute)
	if got := m.run.Prompted(); got != "check the rounding" || m.run.ThroughMod {
		t.Fatalf("5 minutes after its mod reconnected the agent took %q (through the mod: %t), want the annotation typed into the running turn", got, m.run.ThroughMod)
	}
}
