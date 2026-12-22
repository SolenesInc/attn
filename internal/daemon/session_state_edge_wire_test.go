package daemon_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/testworld"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func TestAHookReportedStateReachesTheAppOnTheEdge(t *testing.T) {
	inProcess(t, needsStoppedClock)
	inBubble(t, func(t *testing.T, w *world) {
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
			reported := time.Now()
			if err := step.report(); err != nil {
				t.Fatalf("report %s: %v", step.want, err)
			}
			testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == step.want })
			if lag := time.Since(reported); lag != 0 {
				t.Errorf("%s reached the app %s after the hook reported it", step.want, lag)
			}
		}
	})
}

func TestAnOpenTurnThatStopsMovingGoesStuckOnTime(t *testing.T) {
	inProcess(t, needsStoppedClock)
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
			inBubble(t, func(t *testing.T, w *world) {
				app := w.App()
				if err := w.InjectSession("s1", "s1", w.Path("s1"), "claude"); err != nil {
					t.Fatalf("register: %v", err)
				}
				reported := time.Now()
				if err := tc.report(w); err != nil {
					t.Fatalf("report: %v", err)
				}
				testworld.AwaitSession(app, "s1", func(s protocol.Session) bool {
					return s.State == protocol.SessionStateWorking && protocol.Deref(s.StateReason) == tc.reason
				})

				w.advance(90*time.Second - time.Since(reported))
				show, err := w.Client().SessionShow("s1")
				if err != nil {
					t.Fatalf("session show: %v", err)
				}
				if show.Entry.State != protocol.SessionStateWorking {
					t.Fatalf("after exactly 90s without movement the session is %s, want still working", show.Entry.State)
				}

				stuck := testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == protocol.SessionStateUnknown })
				since := stateSince(t, stuck)
				if deadline := reported.Add(90 * time.Second); !since.After(deadline) || since.After(deadline.Add(time.Millisecond)) {
					t.Errorf("went stuck at %s, want just after %s", since, deadline)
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
	inBubble(t, func(t *testing.T, w *world) {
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
