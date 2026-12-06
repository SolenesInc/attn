package daemon_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestATurnOpensAtAWaitSurvivesTheWorkAndOnlySettleClosesIt(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, watcher, cli := w.App(), w.App(), w.Client()
		if err := w.InjectSession("s1", "s1", w.Path("s1"), "claude"); err != nil {
			t.Fatalf("register: %v", err)
		}
		w.advance(0)
		report := func(state protocol.SessionState, send func() error) protocol.Session {
			t.Helper()
			if err := send(); err != nil {
				t.Fatalf("report %s: %v", state, err)
			}
			w.advance(0)
			shown := sessionStateLastShown(t, app)
			if shown.State != state {
				t.Fatalf("the app shows %s, want %s", shown.State, state)
			}
			return shown
		}
		working := func() error {
			return cli.UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateWorking)
		}
		waiting := func() error {
			return cli.UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateWaitingInput)
		}
		settle := func() error {
			app.Send(protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: "s1"})
			return nil
		}

		if launching := sessionStateLastShown(t, app); protocol.Deref(launching.TurnOwed) {
			t.Fatal("a launching session owes a turn")
		}
		if protocol.Deref(report(protocol.SessionStateWorking, working).TurnOwed) {
			t.Fatal("a session at work owes a turn")
		}
		if err := cli.SendStop(protocol.TerminalID(w.Terminal("s1")), "", client.StopFacts{ScheduledWork: 1}); err != nil {
			t.Fatalf("stop: %v", err)
		}
		finished := testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		if !protocol.Deref(finished.TurnOwed) || !turnOpenedAt(t, finished).Equal(stateSince(t, finished)) {
			t.Fatalf("a finished run shows owed=%v opened at %q, want the turn opened as it finished at %s",
				protocol.Deref(finished.TurnOwed), protocol.Deref(finished.TurnOpenedAt), finished.StateSince)
		}

		for _, next := range []struct {
			state protocol.SessionState
			send  func() error
		}{{protocol.SessionStateWorking, working}, {protocol.SessionStateWaitingInput, waiting}} {
			w.advance(time.Second)
			if shown := report(next.state, next.send); !protocol.Deref(shown.TurnOwed) || shown.TurnOpenedAt == nil || *shown.TurnOpenedAt != *finished.TurnOpenedAt {
				t.Fatalf("going %s left the turn owed=%v opened at %q, want it still owed since %q",
					next.state, protocol.Deref(shown.TurnOwed), protocol.Deref(shown.TurnOpenedAt), *finished.TurnOpenedAt)
			}
		}

		if shown := report(protocol.SessionStateWaitingInput, settle); shown.TurnOwed != nil {
			t.Fatal("settle left the turn owed")
		}
		testworld.AwaitStateAfter(watcher, finished, func(s protocol.Session) bool {
			return s.State == protocol.SessionStateWaitingInput && s.TurnOwed == nil
		})
		if protocol.Deref(report(protocol.SessionStateWorking, working).TurnOwed) {
			t.Fatal("going back to work reopened the settled turn")
		}

		w.advance(time.Second)
		if !protocol.Deref(report(protocol.SessionStateWaitingInput, waiting).TurnOwed) {
			t.Fatal("the next wait opened no turn")
		}
		report(protocol.SessionStateWorking, working)
		if protocol.Deref(report(protocol.SessionStateWorking, settle).TurnOwed) {
			t.Fatal("settling while the agent works left the turn owed")
		}
		w.advance(time.Second)
		asking := report(protocol.SessionStatePendingApproval, func() error {
			return cli.RecordNotification(protocol.TerminalID(w.Terminal("s1")), protocol.HookTurnApproval, "Allow edit?")
		})
		if !protocol.Deref(asking.TurnOwed) {
			t.Fatal("an approval request after a settle opened no turn")
		}
	})
}
