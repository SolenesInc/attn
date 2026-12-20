package daemon_test

import (
	"slices"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASnoozeBeforeTheFirstConversationReportStillWakes(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		cwd := w.Path("shop")
		id := w.Spawn(app, fakeagent.Claude, cwd, func(m *protocol.SpawnSessionMessage) { m.ResumePicker = protocol.Ptr(true) })
		terminal := protocol.TerminalID(w.Terminal(id))
		if err := cli.UpdateState(terminal, protocol.StateWaitingInput); err != nil {
			t.Fatal(err)
		}
		testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
		deadline := time.Now().Add(time.Minute)
		snoozeUntil(app, id, deadline)
		testworld.AwaitSession(app, id, func(s protocol.Session) bool { return snoozedUntil(s).Equal(deadline) })
		picked := fakeagent.WriteClaudeTranscript(t, cwd, "first-conversation")
		if err := cli.ObserveAgentConversation(terminal, picked.ConversationID, picked.Path, ""); err != nil {
			t.Fatal(err)
		}
		w.advance(time.Until(deadline))
		testworld.AwaitSession(app, id, func(s protocol.Session) bool {
			return openedAt(s).Equal(deadline) && protocol.Deref(s.TurnOwed) && snoozedUntil(s).IsZero()
		})
	})
}

func TestAClearedConversationsSnoozeStillWakes(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		cwd := w.Path("shop")
		first := w.Spawn(app, fakeagent.Claude, cwd)
		terminal := protocol.TerminalID(w.Terminal(first))
		for _, native := range []string{string(w.terminal(first).Options.ID), "after-clear"} {
			transcript := fakeagent.WriteClaudeTranscript(t, cwd, native)
			if err := cli.ObserveAgentConversation(terminal, transcript.ConversationID, transcript.Path, ""); err != nil {
				t.Fatal(err)
			}
		}
		next := awaitSuccessor(app, first)
		if err := cli.UpdateState(terminal, protocol.StateWaitingInput); err != nil {
			t.Fatal(err)
		}
		testworld.AwaitSession(app, string(next.ID), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
		deadline := time.Now().Add(time.Minute)
		snoozeUntil(app, string(next.ID), deadline)
		testworld.AwaitSession(app, string(next.ID), func(s protocol.Session) bool { return snoozedUntil(s).Equal(deadline) })
		w.advance(time.Until(deadline))
		testworld.AwaitSession(app, string(next.ID), func(s protocol.Session) bool {
			return openedAt(s).Equal(deadline) && protocol.Deref(s.TurnOwed) && snoozedUntil(s).IsZero()
		})
	})
}

func openedAt(s protocol.Session) time.Time {
	opened, _ := time.Parse(time.RFC3339Nano, protocol.Deref(s.TurnOpenedAt))
	return opened
}

func TestAReplacedSnoozeWakesOnlyAtItsOwnDeadline(t *testing.T) {
	inProcess(t, needsTrace)
	inBubble(t, func(t *testing.T, w *world) {
		app := w.App()
		cli := w.Client()
		registerSessions(t, w, cli, "s1")
		if err := cli.UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateWaitingInput); err != nil {
			t.Fatalf("report waiting_input: %v", err)
		}
		testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })

		first := time.Now().Add(time.Minute)
		replacement := time.Now().Add(2 * time.Minute)
		snoozeUntil(app, "s1", first)
		testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return snoozedUntil(s).Equal(first) })
		snoozeUntil(app, "s1", replacement)
		testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return snoozedUntil(s).Equal(replacement) })

		w.advance(time.Minute)
		held := queriedSession(t, cli, "s1")
		if !snoozedUntil(held).Equal(replacement) || protocol.Deref(held.TurnOwed) {
			t.Errorf("after the replaced deadline passed: snoozed until %q, owed %v; want still snoozed and owing nothing",
				protocol.Deref(held.TurnSnoozedUntil), protocol.Deref(held.TurnOwed))
		}

		w.advance(time.Until(replacement))
		testworld.AwaitSession(app, "s1", func(s protocol.Session) bool {
			return openedAt(s).Equal(replacement) && protocol.Deref(s.TurnOwed) && protocol.Deref(s.TurnSnoozedUntil) == ""
		})
	})
}

func TestSnoozingABusySessionKeepsTheDeadline(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	run := w.Launched(session)
	app.TypeLine(session, "run the migration")
	run.Prompted()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	until := time.Now().Add(time.Hour)
	snoozeUntil(app, session, until)
	snoozed := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return snoozedUntil(s).Equal(until) })

	run.Reply("Migrated. <!-- attn:state=idle -->")
	finished := testworld.AwaitStateAfter(app, snoozed, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(finished.TurnOwed) || !snoozedUntil(finished).Equal(until) {
		t.Errorf("the finished run owes %v, snoozed until %q; want no turn and the snooze kept until %s",
			protocol.Deref(finished.TurnOwed), protocol.Deref(finished.TurnSnoozedUntil), until)
	}
}

func TestAPendingSnoozeOutlivesARestart(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	run := w.Launched(session)
	app.TypeLine(session, "add a discount field")
	run.Prompted()
	run.Reply("Before or after tax? <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })

	until := time.Now().Add(time.Hour)
	snoozeUntil(app, session, until)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return snoozedUntil(s).Equal(until) })

	w.restart()
	app = w.App()
	i := slices.IndexFunc(app.Initial.Sessions, func(s protocol.Session) bool { return string(s.ID) == session })
	if i < 0 {
		t.Fatal("the snoozed session did not come back after a restart")
	}
	if got := app.Initial.Sessions[i]; !snoozedUntil(got).Equal(until) || protocol.Deref(got.TurnOwed) {
		t.Errorf("after a restart the session is snoozed until %q and owes %v, want %s and nothing owed",
			protocol.Deref(got.TurnSnoozedUntil), protocol.Deref(got.TurnOwed), until)
	}
}

func snoozedUntil(s protocol.Session) time.Time {
	until, _ := time.Parse(time.RFC3339Nano, protocol.Deref(s.TurnSnoozedUntil))
	return until
}
