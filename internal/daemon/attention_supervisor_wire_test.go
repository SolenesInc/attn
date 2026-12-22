package daemon_test

import (
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/testworld"
)

const supervisorQuestion = "Decide whether this agent's turn should open to the user now."

func supervisorWorld(t *testing.T, answer func(*fakeagent.HeadlessTask)) (*world, *testworld.Peer, chan string) {
	t.Helper()
	return supervisorWorldOf(t, fakeagent.Claude, answer)
}

func supervisorWorldOf(t *testing.T, harness fakeagent.Harness, answer func(*fakeagent.HeadlessTask)) (*world, *testworld.Peer, chan string) {
	t.Helper()
	w := newTitlingWorld(t, harness)
	app, judged := withSupervisor(t, w, answer)
	return w, app, judged
}

func withSupervisor(t *testing.T, w *world, answer func(*fakeagent.HeadlessTask)) (*testworld.Peer, chan string) {
	t.Helper()
	judged := make(chan string, 8)
	app := withSupervisorAnswering(t, w, func(task *fakeagent.HeadlessTask) {
		judged <- task.Prompt
		answer(task)
	}, func(task *fakeagent.HeadlessTask) { task.Answer(`{"verdict":"DONE"}`) })
	return app, judged
}

func withSupervisorAnswering(t *testing.T, w *world, supervisor, classifier func(*fakeagent.HeadlessTask)) *testworld.Peer {
	t.Helper()
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, supervisorQuestion):
			supervisor(task)
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			classifier(task)
		default:
			task.Answer("Refund flow")
		}
	})
	app := w.App()
	setSetting(t, app, "queue_mode_enabled", "true")
	setSetting(t, app, "attention_supervisor", "true")
	setAnalyticsEnabled(app, "true")
	registerSessions(t, w, w.Client(), "reviewer")
	return app
}

type attentionVerdictRecord struct {
	Checkpoint string `json:"checkpoint"`
	Verdict    string `json:"verdict"`
	Decider    string `json:"decider"`
	Label      string `json:"label"`
	Failure    string `json:"failure"`
	Fallback   string `json:"fallback"`
	FollowUp   string `json:"follow_up"`
}

func (r attentionVerdictRecord) String() string {
	record := r.Checkpoint + " " + r.Verdict + " (" + r.Label + ") by " + r.Decider + " failure=" + r.Failure + " follow_up=" + r.FollowUp
	if r.Fallback != "" {
		record += " fallback=" + r.Fallback
	}
	return record
}

func runStreamOnceTheDaemonHasStopped(t *testing.T, w *world, session string) (verdicts []string, quietStops int) {
	t.Helper()
	w.restart()
	secret, err := hex.DecodeString(strings.TrimSpace(readSecret(t, filepath.Join(w.Dir, "analytics-secret"))))
	if err != nil {
		t.Fatal(err)
	}
	subject := analytics.HashSubject(secret, session)
	for _, record := range streamOutbox(t, w.App(), analytics.StreamRun) {
		if record.Subject != subject {
			continue
		}
		switch record.Name {
		case "quiet_stop":
			quietStops++
		case "attention_verdict":
			var verdict attentionVerdictRecord
			if err := json.Unmarshal(record.Props, &verdict); err != nil {
				t.Fatal(err)
			}
			if strings.Contains(string(record.Props), "reason") {
				t.Errorf("an attention record holds the verdict's reason: %s", record.Props)
			}
			verdicts = append(verdicts, verdict.String())
		}
	}
	return verdicts, quietStops
}

func decisionLog(t *testing.T, w *world, session string) []attention.LogEntry {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(w.Dir, attention.DecisionLogFile))
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		t.Fatal(err)
	}
	var entries []attention.LogEntry
	for _, line := range strings.Split(strings.TrimSpace(string(data)), "\n") {
		var entry attention.LogEntry
		if err := json.Unmarshal([]byte(line), &entry); err != nil {
			t.Fatalf("decision log line %q: %v", line, err)
		}
		if string(entry.Session) == session && entry.Kind == attention.LogVerdict {
			entries = append(entries, entry)
		}
	}
	return entries
}

func settledAgent(t *testing.T, w *world, app *testworld.Peer) (string, *fakeagent.Run, protocol.Session) {
	t.Helper()
	return settledAgentOf(t, w, app, fakeagent.Claude)
}

func settledAgentOf(t *testing.T, w *world, app *testworld.Peer, harness fakeagent.Harness) (string, *fakeagent.Run, protocol.Session) {
	t.Helper()
	session, agent, working := agentAtWork(w, app, harness, "shop", "plan the refund flow")
	return session, agent, settleFromApp(app, runEnds(w, app, agent, working, "Planned the refund flow."))
}

func judgedSoFar(judged chan string) []string {
	var prompts []string
	for {
		select {
		case prompt := <-judged:
			prompts = append(prompts, prompt)
		default:
			return prompts
		}
	}
}

func elapsedCheckpoints(t *testing.T, w *world, session string) []attention.LogEntry {
	t.Helper()
	var elapsed []attention.LogEntry
	for _, entry := range decisionLog(t, w, session) {
		if entry.Checkpoint.Elapsed() {
			elapsed = append(elapsed, entry)
		}
	}
	return elapsed
}

func judgedCount(judged chan string) int {
	return len(judgedSoFar(judged))
}

func TestAQuietStopIsJudgedOnceFifteenMinutesAfterTheLastStop(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
		task.Answer(`{"verdict":"OPEN","label":"unread report","reason":"the fix landed and only this session reports it"}`)
	})
	session, agent, settled := settledAgent(t, w, app)
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	noted := runEnds(w, app, agent, working, "Noted the review.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(10 * time.Minute)
	working, _ = notificationRunStarts(t, app, w.Client(), agent, session, noted, "the deploy is in")
	stopped := runEnds(w, app, agent, working, "The deploy found one bug, so I fixed it and landed it.")
	if protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the quiet stop opened a turn: %+v", stopped)
	}

	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(14 * time.Minute)
	if n := judgedCount(judged); n != 0 {
		t.Fatalf("the supervisor judged %d times before 15 minutes passed since the second stop", n)
	}
	w.advance(time.Minute)
	prompts := judgedSoFar(judged)
	if len(prompts) != 1 || !strings.Contains(prompts[0], "I fixed it and landed it.") || strings.Contains(prompts[0], "Noted the review.") ||
		!strings.Contains(prompts[0], `"checkpoint": "stop"`) || !strings.Contains(prompts[0], `"background": []`) {
		t.Fatalf("15 minutes after the second stop the supervisor judged %q, want only the second stop once with its last message", prompts)
	}
	w.advance(30 * time.Minute)
	verdicts, quietStops := runStreamOnceTheDaemonHasStopped(t, w, session)
	if want := []string{"stop open (unread report) by headless/claude-sonnet-fake failure= follow_up=nothing"}; !slices.Equal(verdicts, want) {
		t.Errorf("attention records %q, want %q", verdicts, want)
	}
	if quietStops != 0 {
		t.Errorf("the run stream still holds %d quiet_stop records", quietStops)
	}
	w.restart()
	if n := judgedCount(judged); n != 0 {
		t.Errorf("restarts judged the same facts %d more times", n)
	}
	if logged := decisionLog(t, w, session); len(logged) != 1 || logged[0].Checkpoint != attention.CheckpointStop || logged[0].Verdict != attention.Open {
		t.Errorf("the decision log holds %+v, want the one stop verdict", logged)
	}
}

func TestAQuietVerdictFromACodexAgentsOwnModelOpensNothing(t *testing.T) {
	w, app, judged := supervisorWorldOf(t, fakeagent.Codex, func(task *fakeagent.HeadlessTask) {
		task.Answer(`{"verdict":"QUIET","label":null,"reason":"a watched pull request will wake it"}`)
	})
	session, agent, settled := settledAgentOf(t, w, app, fakeagent.Codex)
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	runEnds(w, app, agent, working, "Pushed the fix; watching the pull request.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)
	if n := judgedCount(judged); n != 1 {
		t.Errorf("the supervisor asked Codex %d times, want 1", n)
	}
	logged := decisionLog(t, w, session)
	if len(logged) != 1 || logged[0].Verdict != attention.Quiet || !strings.HasPrefix(logged[0].Decider, "headless/") || logged[0].Failure != "" {
		t.Fatalf("the decision log holds %+v, want one quiet verdict from Codex's model", logged)
	}
	if logged[0].Label != "" || logged[0].Reason != "a watched pull request will wake it" {
		t.Errorf("the quiet verdict has label %q and reason %q, want no label and the model's reason", logged[0].Label, logged[0].Reason)
	}
	if after := queriedSession(t, w.Client(), session); protocol.Deref(after.TurnOwed) || after.Attention != nil {
		t.Errorf("a quiet verdict opened a turn: %+v", after)
	}
	if got, want := explainedVerdict(t, w, session), "quiet () by "+logged[0].Decider+": a watched pull request will wake it"; got != want {
		t.Errorf("state explain prints the verdict %q, want %q", got, want)
	}
}

func TestAFailedOrRefusedModelCallRecordsQuietWithNoDecider(t *testing.T) {
	t.Run("the model call fails", func(t *testing.T) {
		w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Fail("You've hit your weekly limit") })
		session, agent, settled := settledAgent(t, w, app)
		working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
		runEnds(w, app, agent, working, "Fixed and landed it.")
		w.awaitTimer(daemon.AttentionStopTimer)
		w.advance(attentionStopWait)
		w.advance(attentionFollowUpWindow)
		if n := judgedCount(judged); n != 1 {
			t.Errorf("the supervisor asked the model %d times, want 1", n)
		}
		verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
		if want := []string{"stop quiet () by none failure=harness follow_up=nothing"}; !slices.Equal(verdicts, want) {
			t.Errorf("attention records %q, want %q", verdicts, want)
		}
		if logged := decisionLog(t, w, session); len(logged) != 1 || !strings.Contains(logged[0].Reason, "You've hit your weekly limit") {
			t.Errorf("the decision log holds %+v, want the harness's own failure in the reason", logged)
		}
	})
	t.Run("headless tasks are off", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			t.Errorf("a headless task ran with headless tasks off: %q", task.Prompt)
		})
		app := w.App()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "attention_supervisor", "true")
		setAnalyticsEnabled(app, "true")
		registerSessions(t, w, w.Client(), "reviewer")
		session, agent, working := mailAgentAtWork(w, app, "shop", "plan the refund flow")
		settled := settleFromApp(app, runEnds(w, app, agent, working, "Planned the refund flow. <!-- attn:state=idle -->"))
		working, _ = notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
		runEnds(w, app, agent, working, "Fixed and landed it. <!-- attn:state=idle -->")
		w.awaitTimer(daemon.AttentionStopTimer)
		w.advance(attentionStopWait)
		w.advance(attentionFollowUpWindow)
		verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
		if want := []string{"stop quiet () by none failure=headless_tasks_off follow_up=nothing"}; !slices.Equal(verdicts, want) {
			t.Errorf("attention records %q, want %q", verdicts, want)
		}
	})
}

const (
	attentionStopWait       = 15 * time.Minute
	attentionFollowUpWindow = 30 * time.Minute
)

func TestAVerdictsFollowUpStaysTypedWhenTheUserSnoozesBeforeTypingAndSettlesAfter(t *testing.T) {
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	session, agent, settled := settledAgent(t, w, app)
	working, _ := notificationRunStarts(t, app, w.Client(), agent, session, settled, "the review is in")
	runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	snoozeUntil(app, session, time.Now().Add(2*time.Hour))
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnSnoozedUntil) != "" })
	beforeWake := len(app.Log())
	app.Send(protocol.WakeTurnMessage{Cmd: protocol.CmdWakeTurn, SessionID: protocol.SessionID(session)})
	awake := testworld.AwaitSessionSince(app, beforeWake, session, func(s protocol.Session) bool { return s.TurnSnoozedUntil == nil && protocol.Deref(s.TurnOwed) })
	app.TypeLine(session, "thanks, what's next?")
	agent.Prompted()
	working = testworld.AwaitStateAfter(app, awake, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	stopped := runEnds(w, app, agent, working, "The tax rounding is next.")
	if !protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the user's run stopped with no turn to settle: %+v", stopped)
	}
	settleFromApp(app, stopped)
	verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
	if want := []string{"stop open (unread report) by headless/claude-sonnet-fake failure= follow_up=typed"}; !slices.Equal(verdicts, want) {
		t.Errorf("attention records %q, want %q", verdicts, want)
	}
}

func TestAnAgentSettlingItsOwnTurnIsNotTheFollowUpOfAVerdict(t *testing.T) {
	w, app, _ := supervisorWorld(t, func(task *fakeagent.HeadlessTask) { task.Answer(openAnswer) })
	cli := w.Client()
	session, agent, settled := settledAgent(t, w, app)
	working, _ := notificationRunStarts(t, app, cli, agent, session, settled, "the review is in")
	stopped := runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)
	if logged := decisionLog(t, w, session); len(logged) != 1 {
		t.Fatalf("15 minutes after the quiet stop the decision log holds %+v, want one verdict", logged)
	}

	working, _ = notificationRunStarts(t, app, cli, agent, session, stopped, "the deploy is in")
	if opened, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen); err != nil || opened.Outcome != protocol.AgentTurnOutcomeOpensAtStop {
		t.Fatalf("attn turn open while working = %+v, %v; want it to open at the stop", opened, err)
	}
	stopped = runEnds(w, app, agent, working, "The deploy is live.")
	if !protocol.Deref(stopped.TurnOwed) || !protocol.Deref(stopped.TurnByAgent) {
		t.Fatalf("the agent's stop did not open the turn it asked for: %+v", stopped)
	}
	if closed, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionSettle); err != nil || closed.Outcome != protocol.AgentTurnOutcomeSettled {
		t.Fatalf("attn turn settle = %+v, %v; want settled", closed, err)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.StateSince == stopped.StateSince && !protocol.Deref(s.TurnOwed)
	})
	w.advance(attentionFollowUpWindow)
	verdicts, _ := runStreamOnceTheDaemonHasStopped(t, w, session)
	if want := []string{"stop open (unread report) by headless/claude-sonnet-fake failure= follow_up=nothing"}; !slices.Equal(verdicts, want) {
		t.Errorf("attention records %q, want %q", verdicts, want)
	}
}

func TestABackgroundWaitIsJudgedWhenAnotherChangeFallsDueWithItsTwentyMinuteCheck(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "s1")
		terminal := protocol.TerminalID(w.Terminal("s1"))
		if err := cli.UpdateStateFromHookEvidence(terminal, protocol.StateWorking, "", "user_prompt_submit", "deploy staging"); err != nil {
			t.Fatal(err)
		}
		deploy := protocol.BackgroundTask{ID: protocol.Ptr("bdeploy"), Kind: protocol.Ptr("shell"), Description: protocol.Ptr("Deploy staging"), Command: protocol.Ptr("./deploy.sh staging"), Wakes: protocol.Ptr(protocol.BackgroundTaskWakeExit)}
		if err := cli.SendStop(terminal, "", client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{deploy}}); err != nil {
			t.Fatal(err)
		}
		w.advance(25 * time.Minute)
		if logged := elapsedCheckpoints(t, w, "s1"); len(logged) != 1 || logged[0].Checkpoint != attention.CheckpointElapsed20m {
			t.Fatalf("25 minutes into the wait the decision log holds %+v, want one elapsed_20m checkpoint", logged)
		}
		w.advance(36 * time.Minute)
		if logged := elapsedCheckpoints(t, w, "s1"); len(logged) != 2 || logged[1].Checkpoint != attention.CheckpointElapsed60m {
			t.Fatalf("61 minutes into the wait the decision log holds %+v, want an elapsed_60m checkpoint after the first", logged)
		}
	})
}

func TestABackgroundWaitIsJudgedTwentyMinutesAfterTheLastModelRequest(t *testing.T) {
	inProcess(t, needsTrace)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "s1")
		terminal := protocol.TerminalID(w.Terminal("s1"))
		take := func(prompt string) {
			if err := cli.UpdateStateFromHookEvidence(terminal, protocol.StateWorking, "", "user_prompt_submit", prompt); err != nil {
				t.Fatal(err)
			}
			w.advance(0)
		}
		take("deploy staging")
		deploy := protocol.BackgroundTask{ID: protocol.Ptr("bdeploy"), Kind: protocol.Ptr("shell"), Description: protocol.Ptr("Deploy staging"), Command: protocol.Ptr("./deploy.sh staging"), Wakes: protocol.Ptr(protocol.BackgroundTaskWakeExit)}
		if err := cli.SendStop(terminal, "", client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{deploy}}); err != nil {
			t.Fatal(err)
		}
		w.advance(19 * time.Minute)
		if logged := elapsedCheckpoints(t, w, "s1"); len(logged) != 0 {
			t.Fatalf("19 minutes into the wait the decision log holds %+v", logged)
		}
		w.advance(time.Minute)
		if logged := elapsedCheckpoints(t, w, "s1"); len(logged) != 1 || !strings.Contains(string(logged[0].Facts), "./deploy.sh staging") {
			t.Fatalf("20 minutes into the wait the decision log holds %+v, want one elapsed_20m checkpoint with the deploy", logged)
		}

		w.advance(30 * time.Minute)
		take("the deploy needs a retry")
		if err := cli.SendStop(terminal, "", client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{deploy}}); err != nil {
			t.Fatal(err)
		}
		w.advance(15 * time.Minute)
		if logged := elapsedCheckpoints(t, w, "s1"); len(logged) != 1 {
			t.Fatalf("before 20 minutes passed since the new request the decision log holds %d elapsed checkpoints, want the first alone", len(logged))
		}
		w.advance(5 * time.Minute)
		if logged := elapsedCheckpoints(t, w, "s1"); len(logged) != 2 || logged[1].Checkpoint != attention.CheckpointElapsed20m {
			t.Errorf("20 minutes after the new request the decision log holds %+v, want a second elapsed_20m checkpoint", logged)
		}
	})
}

func TestAForegroundWaitIsJudgedTwentyMinutesAfterTheAgentLastReported(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app := w.App()
		agent := w.bubbleClaude(t, app, "shop")
		toolFinished := func() {
			if err := agent.cli.UpdateState(protocol.TerminalID(agent.self), protocol.StateWorking); err != nil {
				t.Fatal(err)
			}
			w.advance(0)
		}
		app.TypeLine(agent.id, "migrate the orders table")
		agent.term.ProgramStatus(pty.ProgramWorking)
		w.advance(0)
		for range 4 {
			w.advance(10 * time.Minute)
			toolFinished()
		}
		if logged := elapsedCheckpoints(t, w, agent.id); len(logged) != 0 {
			t.Fatalf("40 minutes into a run whose tools finish every 10 minutes the decision log holds %+v, want no elapsed checkpoint", logged)
		}

		w.advance(19 * time.Minute)
		if logged := elapsedCheckpoints(t, w, agent.id); len(logged) != 0 {
			t.Fatalf("19 minutes into a foreground tool the decision log holds %+v", logged)
		}
		w.advance(time.Minute)
		logged := elapsedCheckpoints(t, w, agent.id)
		if len(logged) != 1 || logged[0].Checkpoint != attention.CheckpointElapsed20m || !strings.Contains(string(logged[0].Facts), `"state":"working"`) {
			t.Fatalf("20 minutes into a foreground tool the decision log holds %+v, want one elapsed_20m checkpoint of a working agent", logged)
		}

		toolFinished()
		w.advance(19 * time.Minute)
		if logged := elapsedCheckpoints(t, w, agent.id); len(logged) != 1 {
			t.Fatalf("19 minutes after the tool finished the decision log holds %d elapsed checkpoints, want the first alone", len(logged))
		}
		w.advance(time.Minute)
		if logged := elapsedCheckpoints(t, w, agent.id); len(logged) != 2 || logged[1].Checkpoint != attention.CheckpointElapsed20m {
			t.Fatalf("20 minutes into the next foreground tool the decision log holds %+v, want a second elapsed_20m checkpoint", logged)
		}

		w.restart()
		agent.cli = w.Client()
		w.advance(21 * time.Minute)
		if s := queriedSession(t, agent.cli, agent.id); s.State != protocol.SessionStateWorking {
			t.Fatalf("21 minutes after the restart the agent is %s, want still working in its tool", s.State)
		}
		if logged := elapsedCheckpoints(t, w, agent.id); len(logged) != 2 {
			t.Errorf("21 minutes after a daemon restart the decision log holds %+v, want the restart to start no new 20-minute wait", logged)
		}
	})
}

func TestBackgroundFactsAreUnknownWhenTheHarnessDoesNotSay(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	cwd := registerDelegationCaller(t, w, cli, "caller")
	delegated, err := cli.Delegate(delegateFrom("caller", cwd, "Migrate the first table", fakeagent.Codex))
	if err != nil {
		t.Fatal(err)
	}
	delegate := string(delegated.SessionID)
	run := w.Launched(delegate)
	run.Prompted()
	run.Reply("Migrated it. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, delegate, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if _, raw := attentionFactsOf(t, cli, delegate); !strings.Contains(raw, `"background":"unknown"`) {
		t.Errorf("a Codex agent's facts are %s, want its background unknown", raw)
	}
}

func TestTheSupervisorJudgesWithTheStandardTierWhileTheTurnClassifierKeepsLight(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	supervisorModels, classifierModels := make(chan string, 8), make(chan string, 8)
	app := withSupervisorAnswering(t, w, func(task *fakeagent.HeadlessTask) {
		supervisorModels <- task.Model
		task.Answer(`{"verdict":"QUIET","label":null,"reason":"a watched pull request will wake it"}`)
	}, func(task *fakeagent.HeadlessTask) {
		classifierModels <- task.Model
		task.Answer(`{"verdict":"DONE"}`)
	})
	session, agent, settled := settledAgent(t, w, app)
	quietStop := func(prompt string, since protocol.Session) protocol.Session {
		t.Helper()
		working, _ := notificationRunStarts(t, app, w.Client(), agent, session, since, prompt)
		stopped := runEnds(w, app, agent, working, "Pushed the fix; watching the pull request.")
		w.awaitTimer(daemon.AttentionStopTimer)
		w.advance(attentionStopWait)
		return stopped
	}
	judgedBy := func(want string) {
		t.Helper()
		if got := judgedSoFar(supervisorModels); !slices.Equal(got, []string{want}) {
			t.Errorf("the supervisor asked for %q, want %q", got, want)
		}
		if logged := decisionLog(t, w, session); len(logged) == 0 || logged[len(logged)-1].Decider != "headless/"+want {
			t.Errorf("the decision log holds %+v, want its last verdict by headless/%s", logged, want)
		}
	}

	stopped := quietStop("the review is in", settled)
	judgedBy("claude-sonnet-fake")
	setSetting(t, app, "model_tier_overrides", `[{"harness":"claude","model":"claude-opus-fake","tier":"standard"}]`)
	quietStop("the deploy is in", stopped)
	judgedBy("claude-opus-fake")
	classified := judgedSoFar(classifierModels)
	if len(classified) == 0 || slices.ContainsFunc(classified, func(model string) bool { return model != "claude-haiku-fake" }) {
		t.Errorf("the turn classifier asked for %q, want only the light tier's claude-haiku-fake", classified)
	}
}

func TestConcurrentWorkingAndIdleTransitionsDoNotCancelTheAttentionStopTimer(t *testing.T) {
	inProcess(t, needsBubble)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		w.finishStartupWork()
		app, cli := w.App(), w.Client()
		driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true})
		awaitDriverAvailable(app, "snipe")
		session, run := spawnDriven(w, app, driver, w.Path("s1"))
		terminal := protocol.TerminalID(w.Terminal(session))

		if err := driver.state(run, 1, protocol.StateIdle); err != nil {
			t.Fatal(err)
		}
		owed := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
			return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
		})
		settleFromApp(app, owed)
		w.advance(0)

		reactingWorking := w.PauseAt(pausepoint.MonitorViewReacting + ":" + string(protocol.SessionStateWorking))
		workingErr := make(chan error, 1)
		go func() {
			workingErr <- cli.RecordCompaction(terminal, true, "auto")
		}()
		reactingWorking.Await()

		idleErr := make(chan error, 1)
		go func() {
			idleErr <- cli.RecordCompaction(terminal, false, "auto")
		}()
		w.advance(0)

		reactingWorking.Release()
		if err := <-workingErr; err != nil {
			t.Fatalf("working transition: %v", err)
		}
		if err := <-idleErr; err != nil {
			t.Fatalf("idle transition: %v", err)
		}
		w.advance(0)

		w.advance(attentionStopWait)
		logged := decisionLog(t, w, session)
		if len(logged) != 1 || logged[0].Checkpoint != attention.CheckpointStop {
			t.Fatalf("15 minutes after overlapping working/idle transitions decision log = %+v, want one stop checkpoint", logged)
		}
	})
}

func TestAttentionFactsCarryOpenToolReasonAndConsistentTurnFromCanonicalSnapshot(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "s1")
		terminal := protocol.TerminalID(w.Terminal("s1"))

		if err := cli.UpdateStateFromHookEvidence(terminal, protocol.StateWorking, "", "user_prompt_submit", "run the migration"); err != nil {
			t.Fatal(err)
		}
		w.advance(0)

		applying := w.PauseAt(pausepoint.MonitorViewApplying + ":" + string(protocol.SessionStatePendingApproval))
		if err := cli.RecordNotification(terminal, protocol.HookTurnApproval, "permission_prompt"); err != nil {
			t.Fatal(err)
		}
		applying.Await()
		defer applying.Release()

		facts, raw := attentionFactsOf(t, cli, "s1")
		if facts.State != string(protocol.SessionStatePendingApproval) || !facts.TurnOwed {
			t.Fatalf("facts while applying pending_approval = %s, want state=pending_approval and turn_owed=true", raw)
		}
		if facts.OpenTool == nil || facts.OpenTool.Reason != string(sessionstate.ReasonApprovalOpen) {
			t.Fatalf("open_tool = %+v (raw=%s), want reason=%q", facts.OpenTool, raw, sessionstate.ReasonApprovalOpen)
		}
	})
}
