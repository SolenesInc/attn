package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

const openAnswer = `{"verdict":"OPEN","label":"unread report","reason":"the fix landed and only this session reports it"}`

func stopsQuietlyAndWaitsForItsVerdict(t *testing.T, w *world, app *testworld.Peer) (string, protocol.Session) {
	t.Helper()
	session, agent, settled := settledAgent(t, w, app)
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	stopped := runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
	if protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the quiet stop opened a turn: %+v", stopped)
	}
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)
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

const openLine = "open (unread report) by headless/claude-haiku-fake: the fix landed and only this session reports it"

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

	settled := settleFromApp(app, owed)
	if settled.Attention != nil {
		t.Errorf("the settled turn still carries the verdict: %+v", settled.Attention)
	}
	if got := explainedVerdict(t, w, session); got != openLine {
		t.Errorf("after the settle state explain prints %q, want the verdict still", got)
	}
}

func TestAQuietVerdictOpensNothing(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
		task.Answer(`{"verdict":"QUIET","reason":"the reviewer will report back"}`)
	})
	session, _ := stopsQuietlyAndWaitsForItsVerdict(t, w, app)
	if n := judgedCount(judged); n != 1 {
		t.Fatalf("the supervisor judged the stop %d times, want 1", n)
	}
	if after := queriedSession(t, w.Client(), session); protocol.Deref(after.TurnOwed) || after.Attention != nil {
		t.Errorf("a quiet verdict opened a turn: %+v", after)
	}
	if got, want := explainedVerdict(t, w, session), "quiet () by headless/claude-haiku-fake: the reviewer will report back"; got != want {
		t.Errorf("state explain prints the verdict %q, want %q", got, want)
	}
}

func TestARestartOpensNoTurnTheSupervisorAlreadyOpened(t *testing.T) {
	inBubbleWithAgentsAndVerdicts(t, func(t *testing.T, w *world) {
		var judged atomic.Int32
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion):
				judged.Add(1)
				task.Answer(openAnswer)
			case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Refund flow")
			}
		})
		app, cli := w.TrustedApp(), w.Client()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "attention_supervisor", "true")
		registerSessions(t, w, cli, "peer")
		claude := w.bubbleClaude(t, app, "shop")
		if booted := queriedSession(t, cli, claude.id); protocol.Deref(booted.TurnOwed) {
			settleFromApp(app, booted)
		}
		sendAgentMessage(t, cli, "peer", claude.id, "the review is in")
		w.advance(sessionmonitor.QuietWindow)
		pasted := claude.term.Pasted()
		if len(pasted) != 1 {
			t.Fatalf("attn pasted %q, want one doorbell", pasted)
		}
		claude.take(pasted[0])
		readInbox(t, cli, claude.id, 0)
		claude.reply("The review found one bug, so I fixed it and landed it. <!-- attn:state=idle -->")
		if stopped := queriedSession(t, cli, claude.id); protocol.Deref(stopped.TurnOwed) {
			t.Fatalf("the doorbell's run opened a turn: %+v", stopped)
		}
		w.advance(attentionStopWait)
		testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })

		w.restart()
		claude.cli, app = w.Client(), w.TrustedApp()
		owed := testworld.AwaitSession(app, claude.id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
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
			case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Migration")
			}
		})
		onJudge = func() {}
		app, cli := w.App(), w.Client()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "attention_supervisor", "true")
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
			inBubbleWithAgentsAndVerdicts(t, func(t *testing.T, w *world) {
				var judged atomic.Int32
				w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
					switch {
					case strings.Contains(task.Prompt, supervisorQuestion):
						judged.Add(1)
						task.Answer(openAnswer)
					case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
						task.Answer(`{"verdict":"DONE"}`)
					default:
						task.Answer("Refund flow")
					}
				})
				app, cli := w.TrustedApp(), w.Client()
				setSetting(t, app, "queue_mode_enabled", "true")
				registerSessions(t, w, cli, "peer")
				claude := w.bubbleClaude(t, app, "shop")
				if booted := queriedSession(t, cli, claude.id); protocol.Deref(booted.TurnOwed) {
					settleFromApp(app, booted)
				}
				sendAgentMessage(t, cli, "peer", claude.id, "the review is in")
				w.advance(sessionmonitor.QuietWindow)
				claude.take(claude.term.Pasted()[0])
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
					synctest.Wait()
					claude.cli, app = w.Client(), w.TrustedApp()
					if n := judged.Load(); n != 0 {
						t.Fatalf("restarting while off asked a model %d times, want 0", n)
					}
				}

				setSetting(t, app, "attention_supervisor", "true")
				synctest.Wait()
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
				synctest.Wait()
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
