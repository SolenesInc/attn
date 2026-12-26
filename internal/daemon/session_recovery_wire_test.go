package daemon_test

import (
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func TestARestartAsksForAVerdictOnlyOnAReplyThatHadNone(t *testing.T) {
	const reply = "Should I ship it?"
	judging := func(run *fakeagent.Run, nextAsk func() *fakeagent.HeadlessTask, _ func()) {
		run.Reply(reply)
		nextAsk()
	}
	judged := func(run *fakeagent.Run, nextAsk func() *fakeagent.HeadlessTask, waiting func()) {
		run.Reply(reply)
		nextAsk().Answer(`{"verdict":"WAITING"}`)
		waiting()
	}
	for _, tc := range []struct {
		name         string
		harness      fakeagent.Harness
		beforeStop   func(run *fakeagent.Run, nextAsk func() *fakeagent.HeadlessTask, waiting func())
		whileStopped func(run *fakeagent.Run)
		down         time.Duration
		afterStart   func(w *world, run *fakeagent.Run)
		asks         int32
	}{
		{
			name:       "its verdict still being reached",
			harness:    fakeagent.Claude,
			beforeStop: judging,
			down:       time.Hour,
			asks:       1,
		},
		{
			name:       "Codex, its verdict still being reached",
			harness:    fakeagent.Codex,
			beforeStop: judging,
			down:       time.Minute,
			asks:       1,
		},
		{
			name:         "written while the daemon was down",
			harness:      fakeagent.Claude,
			whileStopped: func(run *fakeagent.Run) { run.Reply(reply) },
			down:         time.Hour,
			asks:         1,
		},
		{
			name:         "written while the daemon was down, its turn ending minutes after the restart",
			harness:      fakeagent.Claude,
			whileStopped: func(run *fakeagent.Run) { run.Stream(reply) },
			down:         time.Hour,
			afterStart: func(w *world, run *fakeagent.Run) {
				w.advance(3 * time.Minute)
				w.advance(sessionmonitor.TranscriptQuietWindow)
				run.ProgramStatus("state=idle")
			},
			asks: 1,
		},
		{
			name:       "its verdict reached, a long restart",
			harness:    fakeagent.Claude,
			beforeStop: judged,
			down:       time.Hour,
		},
		{
			name:       "its verdict reached, a quick restart",
			harness:    fakeagent.Claude,
			beforeStop: judged,
		},
		{
			name:       "Codex, its verdict reached",
			harness:    fakeagent.Codex,
			beforeStop: judged,
			down:       time.Minute,
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newTitlingWorld(t, tc.harness)
			judgeWith := func(judge func(*fakeagent.HeadlessTask)) {
				w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
					if strings.Contains(task.Prompt, "Classify how this assistant message ends") {
						judge(task)
						return
					}
					task.Answer("Shipping")
				})
			}
			asked := make(chan *fakeagent.HeadlessTask, 8)
			judgeWith(func(task *fakeagent.HeadlessTask) { asked <- task })
			nextAsk := func() *fakeagent.HeadlessTask {
				select {
				case task := <-asked:
					return task
				case <-time.After(fakeagent.HangGuard):
					t.Fatalf("the daemon asked for no verdict within %s", fakeagent.HangGuard)
					return nil
				}
			}
			app := w.App()
			session := w.Spawn(app, tc.harness, w.Path("shop"))
			run := w.Launched(session)
			app.TypeLine(session, "add a discount field")
			run.Prompted()
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			owesTheUser := func(s protocol.Session) bool {
				return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
			}
			waiting := func() { testworld.AwaitSession(app, session, owesTheUser) }
			if tc.beforeStop != nil {
				tc.beforeStop(run, nextAsk, waiting)
			}
			w.stopMidWork()
			var asks atomic.Int32
			judgeWith(func(task *fakeagent.HeadlessTask) {
				asks.Add(1)
				task.Answer(`{"verdict":"WAITING"}`)
			})
			if tc.whileStopped != nil {
				tc.whileStopped(run)
			}
			w.elapse(tc.down)
			w.start()
			app = w.App()
			if tc.afterStart != nil {
				tc.afterStart(w, run)
				testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			}

			w.awaitArmed(sessionmonitor.TranscriptPoll)
			w.readTranscripts()
			w.awaitArmed(sessionmonitor.TranscriptPoll)
			w.advance(sessionmonitor.TranscriptQuietWindow)
			if got := asks.Load(); got != tc.asks {
				t.Fatalf("the restarted daemon asked for %d verdicts, want %d", got, tc.asks)
			}
			testworld.AwaitSessionFromConnect(app, session, owesTheUser)
		})
	}
}

func TestRecoveryKeepsEveryConversationThatCanResumeWithItsPaneAndReapsTheRest(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "auto_approve_enabled", "false")
	cwd := w.Path("shop")
	begin := func(agent fakeagent.Harness) (string, *fakeagent.Run) {
		t.Helper()
		session := w.Spawn(app, agent, cwd)
		run := w.Launched(session)
		app.TypeLine(session, "add a discount field to checkout")
		run.Prompted()
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		return session, run
	}
	settleOn := func(session string, run *fakeagent.Run, state protocol.SessionState) {
		t.Helper()
		run.Reply("Done here. <!-- attn:state=" + string(state) + " -->")
		testworld.AwaitSession(app, session, func(s protocol.Session) bool {
			return s.State == state && protocol.Deref(s.StateReason) == "classifier_verdict"
		})
	}

	claudeWorking, _ := begin(fakeagent.Claude)
	claudeAsking, _ := begin(fakeagent.Claude)
	if err := cli.RecordNotification(protocol.TerminalID(w.Terminal(claudeAsking)), protocol.HookTurnApproval, "Allow edit?"); err != nil {
		t.Fatalf("ask for approval: %v", err)
	}
	testworld.AwaitSession(app, claudeAsking, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	codexIdle, codexIdleRun := begin(fakeagent.Codex)
	settleOn(codexIdle, codexIdleRun, protocol.SessionStateIdle)
	claudeWaiting, claudeWaitingRun := begin(fakeagent.Claude)
	settleOn(claudeWaiting, claudeWaitingRun, protocol.SessionStateWaitingInput)
	shell := w.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), cwd)
	lost, lostRun := begin(fakeagent.Claude)
	settleOn(lost, lostRun, protocol.SessionStateIdle)
	sessionRecoveryDeleteTranscript(t, lostRun.ConversationID)
	untouched := w.Spawn(app, fakeagent.Claude, cwd)
	w.Launched(untouched)

	w.restartHoldingRevives()
	sessionRecoveryExpect(t, w.App().Initial,
		[]string{claudeWorking, claudeAsking, codexIdle, claudeWaiting, shell},
		[]string{lost, untouched})

	sessionRecoveryDeleteTranscript(t, codexIdleRun.ConversationID)
	w.stopMidWork()
	w.startHoldingRevives()
	sessionRecoveryExpect(t, w.App().Initial,
		[]string{claudeWorking, claudeAsking, claudeWaiting, shell},
		[]string{codexIdle, lost, untouched})
}

func TestARestartBringsBackEveryAgentItLostAndLeavesShellsToBeOpened(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	w.advance(20 * time.Minute)
	cwd := w.Path("shop")
	converse := func(agent fakeagent.Harness) (string, *fakeagent.Run) {
		t.Helper()
		session := w.Spawn(app, agent, cwd)
		run := w.Launched(session)
		app.TypeLine(session, "add a discount field to checkout")
		run.Prompted()
		run.Reply("Done here. <!-- attn:state=idle -->")
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		return session, run
	}
	claude, claudeRun := converse(fakeagent.Claude)
	codex, codexRun := converse(fakeagent.Codex)
	shell := w.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), cwd)

	w.restart()
	app = w.App()
	if opened := attachRevive(app, claude, 100, 30); !opened.Success {
		t.Errorf("opening an agent while it comes back answered %q", protocol.Deref(opened.Error))
	}
	for session, before := range map[string]*fakeagent.Run{claude: claudeRun, codex: codexRun} {
		if after := w.Launched(session); !after.Resumed || after.ConversationID != before.ConversationID {
			t.Errorf("%s came back as %q, want it resuming conversation %s", session, after.Argv, before.ConversationID)
		}
		testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	}
	if state := queriedSession(t, w.Client(), shell).State; state != protocol.SessionStateRecoverable {
		t.Errorf("the shell is %s, want it recoverable until it is opened", state)
	}
}

func TestARestartKeepsWhetherAnAgentWaitsForTheUser(t *testing.T) {
	for _, tc := range []struct {
		name    string
		reboots bool
	}{
		{name: "the terminals live on"},
		{name: "the terminals end with the daemon", reboots: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if tc.reboots {
				terminalsEndWithDaemon(t)
			}
			w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
			app := w.App()
			before := map[string]protocol.Session{}
			runs := map[string]*fakeagent.Run{}
			for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
				for _, left := range []struct {
					state     protocol.SessionState
					dismissed bool
				}{
					{state: protocol.SessionStateWaitingInput},
					{state: protocol.SessionStateWaitingInput, dismissed: true},
					{state: protocol.SessionStateIdle},
				} {
					session := w.Spawn(app, harness, w.Path("shop"))
					run := w.Launched(session)
					app.TypeLine(session, "add a discount field to checkout")
					run.Prompted()
					run.Reply("The field is in. <!-- attn:state=" + string(left.state) + " -->")
					settled := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
						return s.State == left.state && protocol.Deref(s.StateReason) == "classifier_verdict"
					})
					if left.dismissed {
						settled = settleFromApp(app, settled)
					}
					before[session], runs[session] = settled, run
				}
			}
			w.advance(2 * time.Second)
			for session, run := range runs {
				if run.Harness == fakeagent.Claude {
					run.ProgramStatus("state=done:app=claude-code")
					const suggestion = "run the tests"
					run.ClaudeSuggestion(suggestion)
					app.AwaitScreen(session, suggestion[1:])
				}
			}
			w.advance(2 * time.Second)

			w.restart()
			app = w.App()
			if tc.reboots {
				for session := range runs {
					if runs[session] = w.Launched(session); !runs[session].Resumed {
						t.Fatalf("%s came back as %q, want it resuming its conversation", session, runs[session].Argv)
					}
				}
			}
			w.advance(2 * time.Second)
			for session, run := range runs {
				got, want := queriedSession(t, w.Client(), session), before[session]
				if got.State != want.State || protocol.Deref(got.TurnOwed) != protocol.Deref(want.TurnOwed) {
					t.Errorf("after the restart the %s agent that was %s, turn owed %v, is %s (%s), turn owed %v",
						run.Harness, want.State, protocol.Deref(want.TurnOwed), got.State, protocol.Deref(got.StateReason), protocol.Deref(got.TurnOwed))
				}
				if got.State == protocol.SessionStateWaitingInput && got.StateSince != want.StateSince {
					t.Errorf("after the restart the %s agent waits since %s, want %s, when it asked", run.Harness, got.StateSince, want.StateSince)
				}
			}

			for session, run := range runs {
				app.TypeLine(session, "go on")
				run.Prompted()
				testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
				run.Reply("Finished. <!-- attn:state=idle -->")
				testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool {
					return s.State == protocol.SessionStateIdle && protocol.Deref(s.StateReason) == "classifier_verdict"
				})
			}
		})
	}
}

func sessionRecoveryExpect(t *testing.T, initial protocol.InitialStateMessage, recoverable, reaped []string) {
	t.Helper()
	sessions := map[string]protocol.Session{}
	for _, s := range initial.Sessions {
		sessions[string(s.ID)] = s
	}
	panes := map[string]bool{}
	for _, desktop := range initial.Desktops {
		for _, pane := range desktop.Panes {
			panes[string(pane.SessionID)] = true
		}
	}
	for _, id := range recoverable {
		s, ok := sessions[id]
		if !ok || s.State != protocol.SessionStateRecoverable || s.StateReason != nil || !panes[id] {
			t.Errorf("session %s came back present=%v %s (reason %q) with a pane=%v, want recoverable, unexplained, in its pane",
				id, ok, s.State, protocol.Deref(s.StateReason), panes[id])
		}
	}
	for _, id := range reaped {
		if _, ok := sessions[id]; ok || panes[id] {
			t.Errorf("session %s with nothing to resume survived the restart (session=%v pane=%v)", id, ok, panes[id])
		}
	}
	if !slices.ContainsFunc(initial.Warnings, func(w protocol.DaemonWarning) bool { return w.Code == "stale_sessions_pruned" }) {
		t.Errorf("warnings = %+v, want stale_sessions_pruned", initial.Warnings)
	}
}

func sessionRecoveryDeleteTranscript(t *testing.T, conversationID string) {
	t.Helper()
	removed := 0
	err := filepath.WalkDir(os.Getenv("ATTN_TOOL_HOME"), func(path string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() || !strings.Contains(entry.Name(), conversationID) {
			return err
		}
		removed++
		return os.Remove(path)
	})
	if err != nil || removed == 0 {
		t.Fatalf("delete the transcript of conversation %s: removed %d files (%v)", conversationID, removed, err)
	}
}

func TestOpeningAnAgentJustAsTheDaemonRevivesItAttachesToTheRevivedAgent(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	before := w.Launched(session)
	app.TypeLine(session, "add a discount field to checkout")
	before.Prompted()
	before.Reply("Done here. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	w.stop()
	opening := w.PauseAt(pausepoint.AttachRevivePending)
	reviving := w.startHoldingRevives()
	app = w.App()
	terminal := app.Terminal(session)
	app.Send(protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal),
		AttachPolicy: protocol.Ptr(protocol.AttachPolicyRevive), Cols: protocol.Ptr(100), Rows: protocol.Ptr(30)})
	opening.Await()
	reviving.Release()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State != protocol.SessionStateRecoverable })
	opening.Release()

	opened := testworld.Await(app, protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return string(r.ID) == terminal })
	if !opened.Success {
		t.Errorf("opening the agent the daemon was reviving answered %q", protocol.Deref(opened.Error))
	}
	if after := w.Launched(session); !after.Resumed || after.ConversationID != before.ConversationID {
		t.Errorf("%s came back as %q, want it resuming conversation %s", session, after.Argv, before.ConversationID)
	}
}
