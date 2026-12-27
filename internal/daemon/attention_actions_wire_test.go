package daemon_test

import (
	"database/sql"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

const openAnswer = `{"verdict":"OPEN","label":"unread report","reason":"the fix landed and only this session reports it"}`

func stopsQuietlyAndWaitsForItsVerdict(t *testing.T, w *world, app *testworld.Peer) (string, protocol.Session) {
	t.Helper()
	session, stopped := stopsQuietly(t, w, app)
	w.advance(attentionStopWait)
	return session, stopped
}

func stopsQuietly(t *testing.T, w *world, app *testworld.Peer) (string, protocol.Session) {
	t.Helper()
	session, agent, settled := settledAgent(t, w, app)
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	stopped := runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
	if protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the quiet stop opened a turn: %+v", stopped)
	}
	w.awaitTimer(daemon.AttentionStopTimer)
	return session, stopped
}

func surfacedTurns(t *testing.T, w *world, session string) int {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(w.Dir, attention.DecisionLogFile))
	if os.IsNotExist(err) {
		return 0
	}
	if err != nil {
		t.Fatal(err)
	}
	surfaced := 0
	for _, line := range strings.Split(strings.TrimSpace(string(data)), "\n") {
		var entry attention.LogEntry
		if err := json.Unmarshal([]byte(line), &entry); err != nil {
			t.Fatalf("decision log line %q: %v", line, err)
		}
		if string(entry.Session) == session && entry.Kind == attention.LogSurfaced {
			surfaced++
		}
	}
	return surfaced
}

func explainedVerdict(t *testing.T, w *world, session string) string {
	t.Helper()
	explained, err := w.Client().StateExplain(session)
	if err != nil {
		t.Fatalf("state explain %s: %v", session, err)
	}
	if explained.Verdict == nil {
		return ""
	}
	return attentionLine(*explained.Verdict)
}

func attentionLine(a protocol.SessionAttention) string {
	return a.Verdict.(string) + " (" + protocol.Deref(a.Label) + ") by " + a.Decider + ": " + a.Reason
}

const openLine = "open (unread report) by headless/claude-sonnet-fake: the fix landed and only this session reports it"

func TestAnOpenVerdictOnAQuietStopOpensATurnThatCarriesItsReason(t *testing.T) {
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	owed := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	if got := attentionLine(*owed.Attention); got != openLine {
		t.Errorf("the opened turn carries %q, want %q", got, openLine)
	}
	if got := explainedVerdict(t, w, session); got != openLine {
		t.Errorf("state explain prints the verdict %q, want %q", got, openLine)
	}

	w.advance(10 * time.Minute)
	settled := settleFromApp(app, owed)
	if settled.Attention != nil {
		t.Errorf("the settled turn still carries the verdict: %+v", settled.Attention)
	}
	if got := explainedVerdict(t, w, session); got != openLine {
		t.Errorf("after the settle state explain prints %q, want the verdict still", got)
	}
	if closedAt := protocol.Deref(showSession(t, w.Client(), session).ClosedAt); closedAt != "" {
		t.Errorf("settling the turn an open verdict opened closed the agent at %s", closedAt)
	}
	verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
	if want := []string{"stop open (unread report) by headless/claude-sonnet-fake failure= follow_up=settled"}; !slices.Equal(verdicts, want) {
		t.Errorf("attention records %q, want %q", verdicts, want)
	}
}

func TestARestartOpensNoTurnTheSupervisorAlreadyOpened(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		var judged atomic.Int32
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion):
				judged.Add(1)
				task.Answer(openAnswer)
			case task.JudgesATurn():
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Refund flow")
			}
		})
		app, cli := w.TrustedApp(), w.Client()
		setSetting(t, app, "queue_mode_enabled", "true")
		registerSessions(t, w, cli, "peer")
		claude := w.terminalClaude(t, app, "shop")
		if booted := queriedSession(t, cli, claude.id); protocol.Deref(booted.TurnOwed) {
			settleFromApp(app, booted)
		}
		sendAgentMessage(t, cli, "peer", claude.id, "the review is in")
		claude.tookDoorbells(1)
		readInbox(t, cli, claude.id, 0)
		claude.reply("The review found one bug, so I fixed it and landed it. <!-- attn:state=idle -->")
		if stopped := queriedSession(t, cli, claude.id); protocol.Deref(stopped.TurnOwed) {
			t.Fatalf("the doorbell's run opened a turn: %+v", stopped)
		}
		w.advance(attentionStopWait)
		testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })

		w.restart()
		claude.cli, app = w.Client(), w.TrustedApp()
		owed := testworld.AwaitSessionFromConnect(app, claude.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
		if got := attentionLine(*owed.Attention); got != openLine {
			t.Errorf("after a restart the surfaced turn carries %q, want %q", got, openLine)
		}

		settleFromApp(app, owed)
		w.restart()
		claude.cli = w.Client()
		w.advance(attentionStopWait)
		if after := queriedSession(t, claude.cli, claude.id); protocol.Deref(after.TurnOwed) || after.Attention != nil {
			t.Errorf("a restart reopened the turn the user settled: %+v", after)
		}
		if n := judged.Load(); n != 1 {
			t.Errorf("the supervisor judged the stop %d times across the restarts, want 1", n)
		}
		if n := surfacedTurns(t, w, claude.id); n != 1 {
			t.Errorf("the decision log holds %d surfaced turns, want 1", n)
		}
	})
}

func TestWithTheSupervisorOffNoModelDecidesAndNothingOpens(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	setSetting(t, app, "attention_supervisor", "false")
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if n := judgedCount(judged); n != 0 {
		t.Errorf("the supervisor asked a model %d times while it is off, want 0", n)
	}
	const offLine = "quiet () by none: the attention supervisor is off, so no model decides"
	if got := explainedVerdict(t, w, session); got != offLine {
		t.Fatalf("state explain prints the verdict %q, want %q", got, offLine)
	}
	if after := queriedSession(t, w.Client(), session); protocol.Deref(after.TurnOwed) || after.Attention != nil {
		t.Errorf("with the supervisor off a turn opened: %+v", after)
	}
	if n := surfacedTurns(t, w, session); n != 0 {
		t.Errorf("the decision log holds %d surfaced turns with the supervisor off", n)
	}
	w.advance(attentionFollowUpWindow)
	verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
	if want := []string{"stop quiet () by none failure=supervisor_off follow_up=nothing"}; !slices.Equal(verdicts, want) {
		t.Errorf("attention records %q, want %q", verdicts, want)
	}
}

func TestASlowVerdictForOneSessionDoesNotBlockAnotherSession(t *testing.T) {
	s1Started := make(chan struct{})
	releaseS1 := make(chan struct{})
	var s1Once sync.Once
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
		if strings.Contains(task.Prompt, "session one report") {
			s1Once.Do(func() { close(s1Started) })
			<-releaseS1
		}
		task.Answer(openAnswer)
	})
	defer func() {
		select {
		case <-releaseS1:
		default:
			close(releaseS1)
		}
	}()

	cli := w.Client()
	s1, a1, settled1 := settledAgent(t, w, app)
	w1, _ := notificationRunStarts(t, app, cli, a1, s1, settled1, "review one")
	runEnds(w, app, a1, w1, "session one report")
	w.awaitTimer(daemon.AttentionStopTimer)

	s2, a2, settled2 := settledAgent(t, w, app)
	w2, _ := notificationRunStarts(t, app, cli, a2, s2, settled2, "review two")
	runEnds(w, app, a2, w2, "session two report")
	w.awaitTimer(daemon.AttentionStopTimer)

	advanceDone := make(chan struct{})
	go func() {
		w.advance(attentionStopWait)
		close(advanceDone)
	}()

	<-s1Started
	owed2 := testworld.AwaitSession(app, s2, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	if got := attentionLine(*owed2.Attention); got != openLine {
		t.Errorf("session two opened with %q, want %q", got, openLine)
	}

	close(releaseS1)
	<-advanceDone
	owed1 := testworld.AwaitSession(app, s1, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	if got := attentionLine(*owed1.Attention); got != openLine {
		t.Errorf("session one opened with %q, want %q", got, openLine)
	}
}

func TestStartingWorkDuringJudgingDiscardsStaleVerdict(t *testing.T) {
	t.Run("finished verdict", func(t *testing.T) {
		var onJudge func()
		done := make(chan struct{})
		w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
			onJudge()
			task.Answer(finishedAnswer)
			close(done)
		})
		onJudge = func() {}
		session, agent, settled := settledAgent(t, w, app)
		working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
		stopped := runEnds(w, app, agent, working, "The review found nothing to fix.")
		onJudge = func() {
			app.TypeLine(session, "also cover edge cases")
			agent.Prompted()
			testworld.AwaitStateAfter(app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		}
		w.awaitTimer(daemon.AttentionStopTimer)
		w.advance(attentionStopWait)
		<-done

		if logged := decisionLog(t, w, session); len(logged) != 0 {
			t.Errorf("starting work during judging logged %+v, want none", logged)
		}
		if got := explainedVerdict(t, w, session); got != "" {
			t.Errorf("starting work during judging left state explain verdict %q, want empty", got)
		}
		if notices := supervisorNotices(t, w.Client(), session); len(notices) != 0 {
			t.Errorf("starting work during judging sent notices %q, want none", notices)
		}
	})

	t.Run("dispatcher notice", func(t *testing.T) {
		var onJudge func()
		done := make(chan struct{})
		w := newTitlingWorld(t, fakeagent.Claude)
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion):
				onJudge()
				task.Answer(openDelegateAnswer)
				close(done)
			case task.JudgesATurn():
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Migration")
			}
		})
		onJudge = func() {}
		app, cli := w.App(), w.Client()
		setSetting(t, app, "queue_mode_enabled", "true")
		registerSessions(t, w, cli, "reviewer")
		cwd := registerDelegationCaller(t, w, cli, "caller")
		delegated, err := cli.Delegate(delegateFrom("caller", cwd, "Migrate the first table", fakeagent.Claude))
		if err != nil {
			t.Fatal(err)
		}
		delegate := string(delegated.SessionID)
		agent := w.Launched(delegate)
		agent.Prompted()
		working := testworld.AwaitSession(app, delegate, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		stopped := runEnds(w, app, agent, working, "Migrated the first table.")
		if protocol.Deref(stopped.TurnOwed) {
			stopped = settleFromApp(app, stopped)
		}
		working, _ = notificationRunStarts(t, app, cli, agent, delegate, stopped, "the review is in")
		quiet := runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
		onJudge = func() {
			app.TypeLine(delegate, "add a follow-up test")
			agent.Prompted()
			testworld.AwaitStateAfter(app, quiet, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		}
		w.awaitTimer(daemon.AttentionStopTimer)
		w.advance(attentionStopWait)
		<-done

		if notices := supervisorNotices(t, cli, "caller"); len(notices) != 0 {
			t.Errorf("starting work during judging sent dispatcher notices %q, want none", notices)
		}
		if logged := decisionLog(t, w, delegate); len(logged) != 0 {
			t.Errorf("starting work during judging logged %+v, want none", logged)
		}
	})
}

func TestEnablingTheSupervisorJudgesQuietStopsRecordedWhileOff(t *testing.T) {
	for _, tc := range []struct {
		name    string
		restart bool
	}{
		{name: "in the same daemon"},
		{name: "across a restart", restart: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorldWithVerdicts(t, func(t *testing.T, w *world) {
				var judged atomic.Int32
				w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
					switch {
					case strings.Contains(task.Prompt, supervisorQuestion):
						judged.Add(1)
						task.Answer(openAnswer)
					case task.JudgesATurn():
						task.Answer(`{"verdict":"DONE"}`)
					default:
						task.Answer("Refund flow")
					}
				})
				app, cli := w.TrustedApp(), w.Client()
				setSetting(t, app, "queue_mode_enabled", "true")
				setSetting(t, app, "attention_supervisor", "false")
				registerSessions(t, w, cli, "peer")
				claude := w.terminalClaude(t, app, "shop")
				if booted := queriedSession(t, cli, claude.id); protocol.Deref(booted.TurnOwed) {
					settleFromApp(app, booted)
				}
				sendAgentMessage(t, cli, "peer", claude.id, "the review is in")
				claude.tookDoorbells(1)
				readInbox(t, cli, claude.id, 0)
				claude.reply("The review found one bug, so I fixed it and landed it. <!-- attn:state=idle -->")
				w.advance(attentionStopWait)
				if n := judged.Load(); n != 0 {
					t.Fatalf("while off the supervisor asked a model %d times, want 0", n)
				}
				if got := explainedVerdict(t, w, claude.id); !strings.Contains(got, "by none:") {
					t.Fatalf("while off state explain prints %q, want supervisor_off verdict", got)
				}
				if tc.restart {
					w.restart()
					w.settle()
					claude.cli, app = w.Client(), w.TrustedApp()
					if n := judged.Load(); n != 0 {
						t.Fatalf("restarting while off asked a model %d times, want 0", n)
					}
				}

				setSetting(t, app, "attention_supervisor", "true")
				w.settle()
				owed := testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
				if got := attentionLine(*owed.Attention); got != openLine {
					t.Errorf("enabling the supervisor opened the turn with %q, want %q", got, openLine)
				}
				if got := explainedVerdict(t, w, claude.id); got != openLine {
					t.Errorf("after enabling state explain prints %q, want %q", got, openLine)
				}
				if n := judged.Load(); n != 1 {
					t.Errorf("enabling the supervisor asked a model %d times, want 1", n)
				}

				settleFromApp(app, owed)
				setSetting(t, app, "attention_supervisor", "false")
				setSetting(t, app, "attention_supervisor", "true")
				w.settle()
				if after := queriedSession(t, claude.cli, claude.id); protocol.Deref(after.TurnOwed) || after.Attention != nil {
					t.Errorf("toggling the supervisor reopened a settled turn: %+v", after)
				}
				if n := judged.Load(); n != 1 {
					t.Errorf("toggling the supervisor after settle asked a model %d times, want 1", n)
				}
			})
		})
	}
}

func TestAnUpgradeThatTurnsTheSupervisorOnAsksAModelOnlyAboutAgentsThatStopSinceThen(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		judged := make(chan string, 8)
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion):
				judged <- task.Prompt
				task.Answer(openAnswer)
			case task.JudgesATurn():
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Refund flow")
			}
		})
		app, cli := w.TrustedApp(), w.Client()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "attention_supervisor", "false")
		registerSessions(t, w, cli, "peer")
		stopsQuietlyAfterMail := func(claude *terminalClaude, reply string) {
			t.Helper()
			if owed := queriedSession(t, w.Client(), claude.id); protocol.Deref(owed.TurnOwed) {
				settleFromApp(app, owed)
			}
			sendAgentMessage(t, w.Client(), "peer", claude.id, "the review is in")
			claude.tookDoorbells(1)
			readInbox(t, w.Client(), claude.id, 0)
			claude.reply(reply + " <!-- attn:state=idle -->")
		}
		old, recent := w.terminalClaude(t, app, "shop"), w.terminalClaude(t, app, "till")
		stopsQuietlyAfterMail(old, "Landed the refund fix.")
		w.advance(attentionStopWait)
		if got := explainedVerdict(t, w, old.id); !strings.Contains(got, "by none:") {
			t.Fatalf("while off state explain prints %q, want supervisor_off verdict", got)
		}
		stopsQuietlyAfterMail(recent, "Landed the till fix.")

		upgradeFromABuildWhereTheSupervisorWasAnExperiment(t, w)
		old.cli, recent.cli, app = w.Client(), w.Client(), w.TrustedApp()
		w.advance(attentionStopWait)

		asked := judgedSoFar(judged)
		if len(asked) != 1 || !strings.Contains(asked[0], "Landed the till fix.") {
			t.Errorf("the first start with the supervisor on asked a model %d times, want once, about the agent that had just stopped: %q", len(asked), asked)
		}
		if after := queriedSession(t, w.Client(), old.id); protocol.Deref(after.TurnOwed) {
			t.Errorf("the first start opened the turn of an agent that stopped long before: %+v", after)
		}
		testworld.AwaitSessionFromConnect(app, recent.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	})
}

func TestAnUpgradeThatTurnsTheSupervisorOnAsksNoModelAboutAnAgentAlreadyWaitingOnABackgroundTask(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, false, quietWaitAnswer)
		judged := make(chan string, 8)
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			if strings.Contains(task.Prompt, supervisorQuestion) {
				judged <- task.Prompt
			}
			task.Answer(quietWaitAnswer)
		})
		w.advance(attentionStopWait)
		w.advance(15 * time.Minute)
		if got := explainedVerdict(t, w, agent.claude.id); !strings.Contains(got, "by none:") {
			t.Fatalf("while off state explain prints %q, want supervisor_off verdict", got)
		}

		upgradeFromABuildWhereTheSupervisorWasAnExperiment(t, w)
		if asked := judgedSoFar(judged); len(asked) != 0 {
			t.Errorf("the first start with the supervisor on asked a model %d times about an agent that stopped 30 minutes before: %q", len(asked), asked)
		}
	})
}

func upgradeFromABuildWhereTheSupervisorWasAnExperiment(t *testing.T, w *world) {
	t.Helper()
	w.stop()
	db, err := sql.Open("sqlite3", filepath.Join(w.Dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var stored string
	if err := db.QueryRow(`SELECT value FROM settings WHERE key = ?`, setting.AttentionSupervisor.Key).Scan(&stored); err != nil || stored != "false" {
		t.Fatalf("before the upgrade the home stores %q for the supervisor (%v), want false", stored, err)
	}
	if _, err := db.Exec(`DELETE FROM schema_migrations WHERE version = 1798413296485295`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	w.start()
	w.settle()
	if got := w.App().Initial.Settings[setting.AttentionSupervisor.Key]; got != "true" {
		t.Fatalf("after the upgrade the supervisor is %v, want it on", got)
	}
}

func TestATurnOwedByTheTimeTheVerdictArrivesRefusesTheSurface(t *testing.T) {
	var opensFirst func()
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
		opensFirst()
		task.Answer(openAnswer)
	})
	opensFirst = func() {}
	session, agent, settled := settledAgent(t, w, app)
	opensFirst = func() {
		if outcome, err := w.Client().AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen); err != nil || outcome.Outcome != protocol.AgentTurnOutcomeOpened {
			t.Errorf("attn turn open while the supervisor judged: %+v, %v", outcome, err)
		}
	}
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)

	owed := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	if owed.Attention != nil {
		t.Errorf("the agent's own turn carries the supervisor's verdict: %+v", owed.Attention)
	}
	if n := surfacedTurns(t, w, session); n != 0 {
		t.Errorf("the decision log holds %d surfaced turns, want the surface refused", n)
	}
}

func TestClosingASessionDuringJudgingRecordsNoVerdict(t *testing.T) {
	var onJudge func()
	done := make(chan struct{})
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
		onJudge()
		task.Answer(openAnswer)
		close(done)
	})
	onJudge = func() {}
	session, agent, settled := settledAgent(t, w, app)
	onJudge = func() {
		closeSession(t, w.Client(), session, "done with this session")
		awaitClosed(app, session)
	}
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)
	<-done

	w.advance(attentionFollowUpWindow)
	if logged := decisionLog(t, w, session); len(logged) != 0 {
		t.Errorf("a session closed during judging logged %+v, want none", logged)
	}
	if n := surfacedTurns(t, w, session); n != 0 {
		t.Errorf("a session closed during judging surfaced %d turns, want 0", n)
	}
	if verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session); len(verdicts) != 0 {
		t.Errorf("a session closed during judging emitted follow-up verdicts %q, want none", verdicts)
	}
}

func TestAnUnansweredAskReopensASettledTurnAfterStopWaitAndAcrossRestart(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		var modelCalls atomic.Int32
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion):
				modelCalls.Add(1)
				task.Answer(`{"verdict":"QUIET","label":null,"reason":"nothing else to do"}`)
			case task.JudgesATurn():
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Cache store")
			}
		})
		app, cli := w.TrustedApp(), w.Client()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "asks_enabled", "true")
		claude := w.terminalClaude(t, app, "shop")
		if booted := queriedSession(t, cli, claude.id); protocol.Deref(booted.TurnOwed) {
			settleFromApp(app, booted)
		}

		app.TypeLine(claude.id, "pick a cache store")
		w.settle()
		asked, err := cli.AskOpen(protocol.SessionID(claude.id), "", cacheAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatalf("ask open: %v", err)
		}
		claude.reply("Asked about the store. <!-- attn:state=waiting_input -->")
		owed := testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })

		settleFromApp(app, owed)
		w.advance(attentionStopWait - time.Minute)
		if s := queriedSession(t, cli, claude.id); protocol.Deref(s.TurnOwed) {
			t.Fatalf("before stop wait passed the settled ask reopened early: %+v", s)
		}
		w.advance(time.Minute)
		reopened := testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && s.Attention.Decider == "rule:ask_open"
		})
		if protocol.Deref(reopened.Attention.Label) != "asks you" {
			t.Fatalf("reopened turn carries %+v, want asks you", reopened.Attention)
		}

		snoozeUntil(app, claude.id, w.wall().Add(2*time.Hour))
		testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnSnoozedUntil) != "" })
		w.advance(30 * time.Minute)
		if s := queriedSession(t, cli, claude.id); protocol.Deref(s.TurnOwed) {
			t.Fatalf("a snoozed session with an open ask reopened before snooze ended: %+v", s)
		}
		beforeWake := len(app.Log())
		app.Send(protocol.WakeTurnMessage{Cmd: protocol.CmdWakeTurn, SessionID: protocol.SessionID(claude.id)})
		awake := testworld.AwaitSessionSince(app, beforeWake, claude.id, func(s protocol.Session) bool {
			return s.TurnSnoozedUntil == nil && protocol.Deref(s.TurnOwed)
		})

		settleFromApp(app, awake)
		w.advance(5 * time.Minute)
		w.restart()
		w.settle()
		claude.cli, app = w.Client(), w.TrustedApp()
		if s := queriedSession(t, claude.cli, claude.id); protocol.Deref(s.TurnOwed) {
			t.Fatalf("restarting 5 minutes after settle reopened the ask before 15 minutes passed: %+v", s)
		}
		w.advance(9 * time.Minute)
		if s := queriedSession(t, claude.cli, claude.id); protocol.Deref(s.TurnOwed) {
			t.Fatalf("14 minutes after settle across restart reopened the ask early: %+v", s)
		}
		w.advance(time.Minute)
		reopenedAfterRestart := testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && s.Attention.Decider == "rule:ask_open"
		})

		settleFromApp(app, reopenedAfterRestart)
		w.stop()
		w.advance(attentionStopWait + time.Minute)
		w.start()
		claude.cli, app = w.Client(), w.TrustedApp()
		afterFullRestart := testworld.AwaitSessionFromConnect(app, claude.id, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && s.Attention.Decider == "rule:ask_open"
		})

		answerCacheAsk(t, app, asked.ID)
		handedBack := testworld.AwaitStateAfter(app, afterFullRestart, func(s protocol.Session) bool { return s.TurnOwed == nil && protocol.Deref(s.TurnByAgent) })
		claude.reply("Postgres it is. <!-- attn:state=idle -->")
		testworld.AwaitStateAfter(app, handedBack, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		app.TypeLine(claude.id, "land unit 3")
		w.settle()
		if _, err := claude.cli.AskOpen(protocol.SessionID(claude.id), "", landedAsk, "", w.Path("shop")); err != nil {
			t.Fatalf("tell open: %v", err)
		}
		claude.reply("Unit 3 landed. <!-- attn:state=idle -->")
		toldTurn := testworld.AwaitStateAfter(app, handedBack, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
		settleFromApp(app, toldTurn)
		w.advance(attentionStopWait)
		if s := queriedSession(t, claude.cli, claude.id); protocol.Deref(s.TurnOwed) {
			t.Fatalf("an undismissed tell reopened a settled turn after stop wait: %+v", s)
		}
		if n := modelCalls.Load(); n != 0 {
			t.Errorf("ask_open reopens and settled tell called the supervisor model %d times before restart, want 0", n)
		}
		w.restart()
		claude.cli = w.Client()
		w.advance(attentionStopWait)
		if s := queriedSession(t, claude.cli, claude.id); protocol.Deref(s.TurnOwed) {
			t.Fatalf("an undismissed tell reopened a settled turn across restart: %+v", s)
		}
		if got := explainedVerdict(t, w, claude.id); strings.Contains(got, "rule:ask_open") {
			t.Errorf("an undismissed tell triggered rule:ask_open across restart: %q", got)
		}
	})
}

func TestStuckWatchedChildChainsFallOutOfWakeRegisteredWhileActiveSubtreesStayQuiet(t *testing.T) {
	setupChain := func(t *testing.T) (*world, *testworld.Peer, chan string, string, string, string, string, *fakeagent.Run, protocol.Session) {
		t.Helper()
		w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
			task.Answer(`{"verdict":"OPEN","label":"nothing wakes it","reason":"its watched child stopped with nothing moving it"}`)
		})
		cli := w.Client()
		setSetting(t, app, "asks_enabled", "true")

		pathfinder, pathfinderAgent, pathfinderSettled := settledAgent(t, w, app)
		orchestrator, orchestratorAgent, orchestratorSettled := settledAgent(t, w, app)

		orchSeed, err := cli.SeedPlant(protocol.SessionID(orchestrator), "Orchestrate routines", "Coordinate builders.", "", "")
		if err != nil {
			t.Fatalf("seed plant: %v", err)
		}
		var tended map[string]any
		if err := cli.RunCommand("seed tend", protocol.SessionID(orchestrator), map[string]any{"seed": orchSeed.ID}, &tended); err != nil {
			t.Fatalf("seed tend: %v", err)
		}
		if _, err := cli.SeedWatch(protocol.SessionID(pathfinder), orchSeed.ID, false); err != nil {
			t.Fatalf("seed watch: %v", err)
		}

		delegated, err := cli.Delegate(delegateFrom(orchestrator, w.Path("shop"), "Build the worker", fakeagent.Claude))
		if err != nil {
			t.Fatalf("delegate: %v", err)
		}
		builder := string(delegated.SessionID)
		builderAgent := w.Launched(builder)
		builderAgent.Prompted()
		builderWorking := testworld.AwaitSession(app, builder, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

		orchWorking, _ := notificationRunStarts(t, app, cli, orchestratorAgent, orchestrator, orchestratorSettled, "builder started")
		runEnds(w, app, orchestratorAgent, orchWorking, "Waiting on the builder to finish.")
		w.awaitTimer(daemon.AttentionStopTimer)

		pfWorking, _ := notificationRunStarts(t, app, cli, pathfinderAgent, pathfinder, pathfinderSettled, "orchestrator dispatched")
		runEnds(w, app, pathfinderAgent, pfWorking, "Waiting on the orchestrator.")
		w.awaitTimer(daemon.AttentionStopTimer)

		w.advance(attentionStopWait)
		for name, id := range map[string]string{"orchestrator": orchestrator, "pathfinder": pathfinder} {
			if got := explainedVerdict(t, w, id); !strings.HasPrefix(got, "quiet () by rule:wake_registered:") {
				t.Fatalf("%s while builder works has verdict %q, want quiet by rule:wake_registered", name, got)
			}
			if s := queriedSession(t, cli, id); protocol.Deref(s.TurnOwed) {
				t.Fatalf("%s opened a turn while builder works: %+v", name, s)
			}
		}
		if n := judgedCount(judged); n != 0 {
			t.Fatalf("supervisor called the model %d times while builder works, want 0", n)
		}
		return w, app, judged, pathfinder, orchestrator, orchSeed.ID, builder, builderAgent, builderWorking
	}

	t.Run("child_stopped_with_open_ask", func(t *testing.T) {
		w, app, judged, pathfinder, orchestrator, orchSeedID, builder, builderAgent, builderWorking := setupChain(t)
		cli := w.Client()
		if _, err := cli.AskOpen(protocol.SessionID(builder), "", cacheAsk, "", w.Path("shop")); err != nil {
			t.Fatalf("builder ask: %v", err)
		}
		builderStopped := runEnds(w, app, builderAgent, builderWorking, "Asked the user which store to use.")
		if protocol.Deref(builderStopped.TurnOwed) {
			settleFromApp(app, builderStopped)
		}
		w.awaitTimer(daemon.AttentionStopTimer)
		w.advance(attentionStopWait)

		testworld.AwaitSession(app, builder, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && s.Attention.Decider == "rule:ask_open"
		})
		testworld.AwaitSession(app, orchestrator, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && protocol.Deref(s.Attention.Label) == "nothing wakes it"
		})
		testworld.AwaitSession(app, pathfinder, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && protocol.Deref(s.Attention.Label) == "nothing wakes it"
		})

		prompts := judgedSoFar(judged)
		sawStoppedOrchestrator := false
		for _, prompt := range prompts {
			if strings.Contains(prompt, `"seed": "`+orchSeedID+`"`) &&
				strings.Contains(prompt, `"tender_state": "idle"`) &&
				strings.Contains(prompt, `"tender_active": false`) {
				sawStoppedOrchestrator = true
			}
		}
		if !sawStoppedOrchestrator {
			t.Errorf("pathfinder prompt did not report stopped watched tender %s:\n%q", orchSeedID, prompts)
		}
	})

	t.Run("child_settled_without_ask", func(t *testing.T) {
		w, app, _, pathfinder, orchestrator, _, _, builderAgent, builderWorking := setupChain(t)
		builderStopped := runEnds(w, app, builderAgent, builderWorking, "Stopped without harvesting.")
		if !protocol.Deref(builderStopped.TurnOwed) {
			t.Fatalf("builder's initial stop did not owe a turn: %+v", builderStopped)
		}
		settleFromApp(app, builderStopped)

		testworld.AwaitSession(app, orchestrator, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && protocol.Deref(s.Attention.Label) == "nothing wakes it"
		})
		testworld.AwaitSession(app, pathfinder, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && protocol.Deref(s.Attention.Label) == "nothing wakes it"
		})
	})

	t.Run("child_stopped_across_restart", func(t *testing.T) {
		w, app, _, pathfinder, orchestrator, _, _, builderAgent, builderWorking := setupChain(t)
		builderStopped := runEnds(w, app, builderAgent, builderWorking, "Stopped without harvesting.")
		if !protocol.Deref(builderStopped.TurnOwed) {
			t.Fatalf("builder's initial stop did not owe a turn: %+v", builderStopped)
		}
		w.restart()
		app = w.App()
		testworld.AwaitSession(app, orchestrator, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && protocol.Deref(s.Attention.Label) == "nothing wakes it"
		})
		testworld.AwaitSession(app, pathfinder, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.Attention != nil && protocol.Deref(s.Attention.Label) == "nothing wakes it"
		})
	})
}
