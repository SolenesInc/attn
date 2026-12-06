package daemon_test

import (
	"os"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

var nextRunOfSweep = regexp.MustCompile(`"automation": \{\s+"name": "Sweep",\s+"next_run_in": "([0-9hms]+)"\s+\}`)

func TestTheSupervisorIsToldAnAgentsAutomationRunsItAgainAndDoesNotCallItFinishedBetweenRuns(t *testing.T) {
	w, app, judged := supervisorWorld(t, func(task *fakeagent.HeadlessTask) {
		if nextRunOfSweep.MatchString(task.Prompt) {
			task.Answer(`{"verdict":"QUIET","label":null,"reason":"its automation runs it again"}`)
			return
		}
		task.Answer(finishedAnswer)
	})
	cli := w.Client()
	if err := os.MkdirAll(w.Path(""), 0o755); err != nil {
		t.Fatal(err)
	}
	spec := strings.Replace(automationSingletonSpec(w, "Sweep", "latest", ""), "*/2 * * * *", "@every 20m", 1)
	id := applyAutomation(t, cli, spec).ID
	w.tickSchedulesUntil("the schedule's first look", func() bool { return true })
	w.advance(19 * time.Minute)
	first := awaitNextDeliveredRun(t, w, app, id)
	session := string(protocol.Deref(first.SessionID))
	agent := w.Launched(session)
	agent.Prompted()
	working := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	settled := settleFromApp(app, runEnds(w, app, agent, working, "Swept the branches."))

	w.advance(19 * time.Minute)
	second := awaitNextDeliveredRun(t, w, app, id, first.ID)
	if got := string(protocol.Deref(second.SessionID)); got != session {
		t.Fatalf("the second run went to %s, want the singleton's agent %s", got, session)
	}
	agent.DeliveredPrompt()
	working = testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	stopped := runEnds(w, app, agent, working, "Swept again. Nothing is left and no follow-up is needed.")
	if protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the automation's second run opened a turn: %+v", stopped)
	}
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)

	prompts := judgedSoFar(judged)
	if len(prompts) != 1 {
		t.Fatalf("the supervisor judged the agent %d times after its stop, want once", len(prompts))
	}
	told := nextRunOfSweep.FindStringSubmatch(prompts[0])
	if told == nil {
		t.Fatalf("the supervisor's facts name no next run of Sweep:\n%s", prompts[0])
	}
	if in, err := time.ParseDuration(told[1]); err != nil || in <= 4*time.Minute || in > 5*time.Minute {
		t.Errorf("the supervisor was told Sweep runs again in %s (%v), want the 5 minutes left of its 20 after a 15 minute stop", told[1], err)
	}
	logged := decisionLog(t, w, session)
	if len(logged) != 1 || logged[0].Verdict != attention.Quiet {
		t.Fatalf("the decision log holds %+v, want one quiet verdict", logged)
	}
	if after := queriedSession(t, cli, session); after.Attention != nil || protocol.Deref(after.TurnOwed) {
		t.Errorf("between runs the agent carries %+v owed=%v, want no finished mark and no turn", after.Attention, protocol.Deref(after.TurnOwed))
	}
	if notices := supervisorNotices(t, cli, session); len(notices) != 0 {
		t.Errorf("between runs the agent got the notices %q, want none", notices)
	}

	applyAutomation(t, cli, automationEditSpec(id, strings.Replace(spec, "prompt: Sweep.", "prompt: Sweep the tags too.", 1)))
	w.advance(5 * time.Minute)
	third := awaitNextDeliveredRun(t, w, app, id, first.ID, second.ID)
	replacement := string(protocol.Deref(third.SessionID))
	if replacement == session {
		t.Fatalf("after its prompt changed Sweep ran %s again, want a replacement session", session)
	}
	if _, facts := attentionFactsOf(t, cli, session); !strings.Contains(facts, `"automation":{"name":"Sweep","replaced":true}`) {
		t.Errorf("the facts of the agent Sweep replaced do not say so: %s", facts)
	}
	if _, facts := attentionFactsOf(t, cli, replacement); !strings.Contains(facts, `"automation":{"name":"Sweep","next_run_in":`) {
		t.Errorf("the facts of Sweep's new agent name no next run: %s", facts)
	}

	setAutomationEnabled(t, cli, id, false)
	if _, facts := attentionFactsOf(t, cli, replacement); strings.Contains(facts, `"automation"`) {
		t.Errorf("with its automation disabled the agent's facts still name a next run: %s", facts)
	}
}

func TestTheSupervisorDoesNotJudgeACrewMember(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	app, judged := withSupervisor(t, w, func(task *fakeagent.HeadlessTask) { task.Answer(finishedAnswer) })
	cli := w.Client()
	member := string(startCrew(t, cli, "keel", "").SessionID)
	keel := w.Launched(member)
	keel.Prompted()
	working := testworld.AwaitSession(app, member, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	resting := settleFromApp(app, runEnds(w, app, keel, working, "Morning."))
	working, _ = notificationRunStarts(t, app, cli, keel, member, resting, "the review is in")
	if stopped := runEnds(w, app, keel, working, "Noted the review. Nothing is left for me."); protocol.Deref(stopped.TurnOwed) {
		t.Fatalf("the crew member's notification run opened a turn: %+v", stopped)
	}

	session, agent, settled := settledAgent(t, w, app)
	working, _ = notificationRunStarts(t, app, cli, agent, session, settled, "the deploy is in")
	runEnds(w, app, agent, working, "Noted the deploy.")
	w.awaitTimer(daemon.AttentionStopTimer)
	w.advance(attentionStopWait)

	prompts := judgedSoFar(judged)
	if len(prompts) != 1 || !strings.Contains(prompts[0], "Noted the deploy.") {
		t.Errorf("15 minutes after both stops the supervisor judged %d agents, want only the one that is no crew member:\n%s", len(prompts), strings.Join(prompts, "\n---\n"))
	}
	if logged := decisionLog(t, w, member); len(logged) != 0 {
		t.Errorf("the decision log holds %+v for the crew member, want nothing", logged)
	}
}
