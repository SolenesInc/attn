package daemon_test

import (
	"go/ast"
	"go/parser"
	"go/token"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMonitorRuntimeFactsEmbedSnapshotAndDecodeLegacyPayloads(t *testing.T) {
	daemon.VerifyMonitorRuntimeFactsAndLegacyDecode(t, t.TempDir())
}

func TestConsumersEvaluateCarriedSnapshotAfterLiveStateMutates(t *testing.T) {
	daemon.VerifyConsumersEvaluateCarriedSnapshotAfterLiveMutation(t, t.TempDir())
}

func TestBusHoldBlocksUnappliedMonitorFactsAheadOfApplyView(t *testing.T) {
	daemon.VerifyBusHoldBlocksUnappliedMonitorFactsAndReleasesOnApplyAndForget(t, t.TempDir())
}

func TestUnrelatedAnnounceDuringMonitorApplyCannotLeakFactsInBubble(t *testing.T) {
	for _, tc := range []struct {
		name  string
		pause string
	}{
		{"runtime_saved", pausepoint.MonitorRuntimeSaved},
		{"view_applying", pausepoint.MonitorViewApplying},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inProcess(t, needsBubble)
			inBubble(t, func(t *testing.T, w *world) {
				app, cli := w.App(), w.Client()
				setAnalyticsEnabled(app, "true")
				setSetting(t, app, "asks_enabled", "true")
				registerSessions(t, w, cli, "s1")
				terminal := protocol.TerminalID(w.Terminal("s1"))

				if err := cli.UpdateStateFromHookEvidence(terminal, protocol.StateWorking, "", "user_prompt_submit", "run checks"); err != nil {
					t.Fatal(err)
				}
				testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
				w.advance(0)

				cursorOf := func(name string) int {
					for _, c := range busStatus(t, app).Consumers {
						if c.Name == name {
							return c.Cursor
						}
					}
					t.Fatalf("consumer %s missing from bus status", name)
					return 0
				}
				cursorBefore := cursorOf("analytics-mirror")
				logBefore := len(app.Log())

				held := w.PauseAt(tc.pause + ":" + string(protocol.SessionStatePendingApproval))
				notifyErr := make(chan error, 1)
				go func() {
					notifyErr <- cli.RecordNotification(terminal, protocol.HookTurnApproval, "permission_prompt")
				}()
				held.Await()

				if _, err := cli.AskOpen("s1", "", ":::question\nProceed?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("s1")); err != nil {
					held.Release()
					t.Fatal(err)
				}
				w.advance(10 * time.Second)

				if got := cursorOf("analytics-mirror"); got != cursorBefore {
					held.Release()
					t.Fatalf("analytics-mirror cursor advanced to %d while monitor paused at %s (before=%d)", got, tc.pause, cursorBefore)
				}
				for _, raw := range app.Log()[logBefore:] {
					text := string(raw)
					if strings.Contains(text, `"pending_approval"`) || strings.Contains(text, `"asks_updated"`) {
						held.Release()
						t.Fatalf("WS leaked event ahead of ApplyView while paused at %s: %s", tc.pause, text)
					}
				}

				held.Release()
				if err := <-notifyErr; err != nil {
					t.Fatalf("RecordNotification: %v", err)
				}
				testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
				w.advance(0)

				if got := cursorOf("analytics-mirror"); got <= cursorBefore {
					t.Fatalf("analytics-mirror cursor = %d after Release, want > %d", got, cursorBefore)
				}
			})
		})
	}
}

func TestMonitorSaveDuringStartBindingDoesNotStallBusOrDropReaction(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	binding := w.PauseAt(pausepoint.ConversationCandidateStart)
	saved := w.PassesOf(pausepoint.MonitorRuntimeSaved + ":" + string(protocol.SessionStatePendingApproval))
	bound := w.PassesOf(pausepoint.ConversationCandidateBound)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")

	other := w.Spawn(app, fakeagent.Claude, w.Path("other"))
	w.Launched(other)

	first := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(first)
	terminal := protocol.TerminalID(app.Terminal(first))
	app.TypeLine(first, "first prompt")
	agent.Prompted()
	agent.Reply("Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, first, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })

	app.TypeLine(first, "/clear")
	agent.Prompted()
	binding.Await()
	released := false
	defer func() {
		if !released {
			binding.Release()
		}
	}()
	next := awaitSuccessor(app, first)

	notifyMark := len(app.Log())
	if err := cli.RecordNotification(terminal, protocol.HookTurnApproval, "permission_prompt"); err != nil {
		t.Fatalf("RecordNotification: %v", err)
	}
	<-saved
	if _, err := cli.AskOpen(protocol.SessionID(other), "", ":::question\nProceed?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("other")); err != nil {
		t.Fatalf("AskOpen: %v", err)
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		return len(m.Asks) == 1
	})
	testworld.AwaitSessionSince(app, notifyMark, string(next.ID), func(s protocol.Session) bool {
		return s.State == protocol.SessionStatePendingApproval
	})

	released = true
	binding.Release()
	<-bound
	if got := queriedSession(t, cli, string(next.ID)); got.State != protocol.SessionStatePendingApproval {
		t.Fatalf("after bind finished, session %s state = %s, want pending_approval", next.ID, got.State)
	}
}

func TestCanonicalRuntimeViewAgreesAcrossBoundOutpostAndUnboundSessions(t *testing.T) {
	daemon.VerifyCanonicalRuntimeViewAcrossSources(t, t.TempDir())
}

func TestNoExternalMonitorSnapshotCallsOutsideMonitorsGo(t *testing.T) {
	paths, err := filepath.Glob("*.go")
	if err != nil {
		t.Fatalf("glob daemon files: %v", err)
	}
	fset := token.NewFileSet()
	for _, path := range paths {
		if strings.HasSuffix(path, "_test.go") || filepath.Base(path) == "monitors.go" {
			continue
		}
		file, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			t.Fatalf("parse %s: %v", path, err)
		}
		ast.Inspect(file, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok {
				return true
			}
			sel, ok := call.Fun.(*ast.SelectorExpr)
			if !ok || sel.Sel.Name != "Snapshot" {
				return true
			}
			if len(call.Args) != 0 {
				return true
			}
			recv := exprText(sel.X)
			if strings.Contains(strings.ToLower(recv), "monitor") {
				t.Errorf("%s: external monitor.Snapshot() call outside monitors.go (%s.Snapshot())", fset.Position(call.Pos()), recv)
			}
			return true
		})
	}
}

func exprText(expr ast.Expr) string {
	switch e := expr.(type) {
	case *ast.Ident:
		return e.Name
	case *ast.SelectorExpr:
		return exprText(e.X) + "." + e.Sel.Name
	case *ast.CallExpr:
		return exprText(e.Fun)
	default:
		return ""
	}
}
