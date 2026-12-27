package daemon_test

import (
	"encoding/json"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/testworld"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func TestAHookReportedStateReachesTheAppOnTheEdge(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		cli := w.Client()
		if err := w.InjectSession("s1", "s1", w.Path("s1"), "claude"); err != nil {
			t.Fatalf("register: %v", err)
		}
		for _, step := range []struct {
			report func() error
			want   protocol.SessionState
		}{
			{func() error {
				return cli.UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateWorking)
			}, protocol.SessionStateWorking},
			{func() error {
				return cli.RecordNotification(protocol.TerminalID(w.Terminal("s1")), protocol.HookTurnApproval, "Allow edit?")
			}, protocol.SessionStatePendingApproval},
			{func() error {
				return cli.UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateWorking)
			}, protocol.SessionStateWorking},
			{func() error {
				return cli.UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateWaitingInput)
			}, protocol.SessionStateWaitingInput},
		} {
			if err := step.report(); err != nil {
				t.Fatalf("report %s: %v", step.want, err)
			}
			testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == step.want })
		}
	})
}

func TestAnAgentThatStartsWaitingWhileTheSessionListIsSentStaysWaitingInTheApp(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		if err := w.InjectSession("s1", "s1", w.Path("s1"), "claude"); err != nil {
			t.Fatalf("register: %v", err)
		}
		terminal := protocol.TerminalID(w.Terminal("s1"))
		if err := cli.UpdateState(terminal, protocol.StateWorking); err != nil {
			t.Fatalf("report working: %v", err)
		}
		w.settle()

		built, publisherWaits := w.PauseAt(pausepoint.SessionsListBuilt), w.PauseAt(pausepoint.BusPublisherWaits)
		registered, told := make(chan error, 1), make(chan struct{})
		go func() { registered <- w.InjectSession("s2", "s2", w.Path("s2"), "claude") }()
		built.Await()
		waits := func(s protocol.Session) bool {
			return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
		}
		go func() {
			defer close(told)
			if err := cli.UpdateState(terminal, protocol.StateWaitingInput); err != nil {
				t.Errorf("report waiting: %v", err)
				return
			}
			testworld.AwaitSession(app, "s1", waits)
		}()
		if publisherWaits.AwaitBefore(told) {
			publisherWaits.Release()
		}
		built.Release()
		<-told
		if err := <-registered; err != nil {
			t.Fatalf("register a second session: %v", err)
		}
		w.settle()

		var last protocol.Session
		for _, raw := range app.Log() {
			var shown struct {
				Session  *protocol.Session  `json:"session"`
				Sessions []protocol.Session `json:"sessions"`
			}
			if json.Unmarshal(raw, &shown) != nil {
				continue
			}
			if shown.Session != nil {
				shown.Sessions = append(shown.Sessions, *shown.Session)
			}
			for _, session := range shown.Sessions {
				if session.ID == "s1" {
					last = session
				}
			}
		}
		if !waits(last) {
			t.Fatalf("the app was last told that s1 is %s with turn owed %v, want waiting_input with its turn open for the user", last.State, protocol.Deref(last.TurnOwed))
		}
	})
}

func TestAnOpenTurnThatStopsMovingGoesStuckOnTime(t *testing.T) {
	for _, tc := range []struct {
		name   string
		report func(w *world) error
		reason string
	}{
		{"an open bracket", func(w *world) error {
			return w.Client().UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateWorking)
		}, "bracket_open"},
		{"a compaction", func(w *world) error {
			return w.Client().RecordCompaction(protocol.TerminalID(w.Terminal("s1")), true, "auto")
		}, "compacting"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorld(t, func(t *testing.T, w *world) {
				app := w.App()
				if err := w.InjectSession("s1", "s1", w.Path("s1"), "claude"); err != nil {
					t.Fatalf("register: %v", err)
				}
				reported := w.during(func() {
					if err := tc.report(w); err != nil {
						t.Fatalf("report: %v", err)
					}
					testworld.AwaitSession(app, "s1", func(s protocol.Session) bool {
						return s.State == protocol.SessionStateWorking && protocol.Deref(s.StateReason) == tc.reason
					})
				})

				w.advance(89 * time.Second)
				show, err := w.Client().SessionShow("s1")
				if err != nil {
					t.Fatalf("session show: %v", err)
				}
				if show.Entry.State != protocol.SessionStateWorking {
					t.Fatalf("after 89s without movement the session is %s, want still working", show.Entry.State)
				}

				w.advance(time.Second)
				stuck := testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == protocol.SessionStateUnknown })
				since := stateSince(t, stuck)
				if due := (span{from: reported.from.Add(90 * time.Second), to: w.wall()}); !due.holds(since) {
					t.Errorf("went stuck at %s, want %s", since, due)
				}
				if reason := protocol.Deref(stuck.StateReason); reason != "stuck" {
					t.Errorf("stuck session's reason is %q, want stuck", reason)
				}
			})
		})
	}
}

func TestAGuardedApprovalSurfacesExactlyAfterItsDwell(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "auto_approve_enabled", "true")
	codex, _, working := codexAtWork(t, w, app)

	if err := cli.UpdateState(protocol.TerminalID(w.Terminal(codex)), protocol.StatePendingApproval); err != nil {
		t.Fatalf("permission request: %v", err)
	}
	w.awaitArmed(sessionmonitor.ReviewerDwellTimer)
	w.advance(time.Minute - time.Nanosecond)
	if s := queriedSession(t, cli, codex); s.State != protocol.SessionStateWorking {
		t.Fatalf("inside the dwell the approval already shows as %s", s.State)
	}
	w.advance(time.Nanosecond)
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
}

func TestWhatCodexShowsTheUserSurfacesAtOnceDespiteItsReviewer(t *testing.T) {
	for _, c := range []struct {
		name, fields    string
		approvalInDwell bool
	}{
		{"blocked", "state=blocked", false},
		{"a question", "state=blocked:kind=question", false},
		{"a login", "state=blocked:kind=auth", false},
		{"a permission prompt", "state=blocked:kind=permission", false},
		{"a permission prompt after a permission request", "state=blocked:kind=permission", true},
	} {
		t.Run(c.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex)
			app, cli := w.App(), w.Client()
			setSetting(t, app, "auto_approve_enabled", "true")
			codex, run, working := codexAtWork(t, w, app)

			if c.approvalInDwell {
				if err := cli.UpdateState(protocol.TerminalID(w.Terminal(codex)), protocol.StatePendingApproval); err != nil {
					t.Fatalf("permission request: %v", err)
				}
				w.awaitArmed(sessionmonitor.ReviewerDwellTimer)
				if s := queriedSession(t, cli, codex); s.State != protocol.SessionStateWorking {
					t.Fatalf("while the reviewer decides the approval already shows as %s", s.State)
				}
			}

			run.ProgramStatus(c.fields + ":app=codex")
			testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
		})
	}
}

func TestAHookThatStrongerEvidenceOutranksDoesNotMoveTheSession(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		cli := w.Client()
		if err := w.InjectSession("s1", "s1", w.Path("s1"), "claude"); err != nil {
			t.Fatalf("register: %v", err)
		}
		if err := cli.RecordNotification(protocol.TerminalID(w.Terminal("s1")), protocol.HookTurnApproval, "Allow edit?"); err != nil {
			t.Fatalf("notify: %v", err)
		}
		testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
		w.advance(time.Second)
		before := stateChangesOf(app, "s1")

		if err := cli.UpdateState(protocol.TerminalID(w.Terminal("s1")), protocol.StateIdle); err != nil {
			t.Fatalf("report idle: %v", err)
		}
		w.advance(time.Second)

		if after := stateChangesOf(app, "s1"); after != before {
			t.Fatalf("a hook reporting idle over an open approval broadcast %d state changes", after-before)
		}
		show, err := cli.SessionShow("s1")
		if err != nil {
			t.Fatalf("session show: %v", err)
		}
		if show.Entry.State != protocol.SessionStatePendingApproval {
			t.Fatalf("the hook moved the session to %s over its open approval", show.Entry.State)
		}
	})
}

func stateChangesOf(p *testworld.Peer, id string) int {
	changes := 0
	for _, e := range p.Received() {
		if e.Event == protocol.EventSessionStateChanged && e.Session != nil && string(e.Session.ID) == id {
			changes++
		}
	}
	return changes
}

func stateSince(t testing.TB, s protocol.Session) time.Time {
	t.Helper()
	since, err := time.Parse(time.RFC3339Nano, s.StateSince)
	if err != nil {
		t.Fatalf("state_since %q: %v", s.StateSince, err)
	}
	return since
}
