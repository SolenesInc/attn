package daemon_test

import (
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	stuckWaitAnswer  = `{"verdict":"OPEN","label":"stuck wait","reason":"a staging deploy ends within 10 min"}`
	quietWaitAnswer  = `{"verdict":"QUIET","reason":"a staging deploy can take this long"}`
	waitNoticeHeader = "attn supervisor · background wait check"
	noticeAnswerTime = 5 * time.Minute
)

type waitingAgent struct {
	t      *testing.T
	w      *world
	app    *testworld.Peer
	claude *terminalClaude
	deploy protocol.BackgroundTask
	rings  int
}

func waitingOnADeploy(t *testing.T, w *world, supervisor bool, elapsedAnswer string) *waitingAgent {
	t.Helper()
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, supervisorQuestion) && strings.Contains(task.Prompt, `"checkpoint": "elapsed_`):
			task.Answer(elapsedAnswer)
		case strings.Contains(task.Prompt, supervisorQuestion):
			task.Answer(quietWaitAnswer)
		case task.JudgesATurn():
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Deploy work")
		}
	})
	app := w.TrustedApp()
	setSetting(t, app, "queue_mode_enabled", "true")
	if supervisor {
		setSetting(t, app, "attention_supervisor", "true")
	}
	claude := w.terminalClaude(t, app, "shop")
	if booted := queriedSession(t, claude.cli, claude.id); protocol.Deref(booted.TurnOwed) {
		settleFromApp(app, booted)
	}
	agent := &waitingAgent{t: t, w: w, app: app, claude: claude, deploy: protocol.BackgroundTask{ID: protocol.Ptr("bdeploy"), Kind: protocol.Ptr("shell"),
		Description: protocol.Ptr("Deploy staging"), Command: protocol.Ptr("./deploy.sh staging"), Wakes: protocol.Ptr(protocol.BackgroundTaskWakeExit)}}
	claude.take("deploy staging")
	agent.stopsWaiting("Started the staging deploy in the background; I'll report when it ends.")
	if owed := agent.session(); protocol.Deref(owed.TurnOwed) {
		settleFromApp(app, owed)
	}
	return agent
}

func (a *waitingAgent) stopsWaiting(text string) {
	a.t.Helper()
	a.w.settle()
	a.claude.cli = a.w.Client()
	a.claude.transcript.Answer(text + " <!-- attn:state=idle -->")
	a.claude.stop(client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{a.deploy}})
	a.w.advance(0)
}

func (a *waitingAgent) answers(text string) {
	a.t.Helper()
	rings := a.claude.promptsContaining(inboxDoorbell)
	if rings <= a.rings {
		a.t.Fatalf("the agent took the prompts %q, want a doorbell for the notice", a.claude.prompts())
	}
	a.rings = rings
	a.stopsWaiting(text)
}

func (a *waitingAgent) ignoresRings() {
	a.claude.term.OnSubmit(func(string) {})
}

func (a *waitingAgent) restart() {
	a.t.Helper()
	a.w.restart()
	a.claude.cli = a.w.Client()
	a.app = a.w.TrustedApp()
}

func (a *waitingAgent) notices() []string {
	a.t.Helper()
	return supervisorNotices(a.t, a.w.Client(), a.claude.id)
}

func (a *waitingAgent) noticeOnly(when, want string) string {
	a.t.Helper()
	notices := a.notices()
	if len(notices) != 1 || !strings.Contains(notices[0], want) {
		a.t.Fatalf("%s the agent got the notices %q, want one containing %q", when, notices, want)
	}
	return notices[0]
}

func (a *waitingAgent) noNotice(when string) {
	a.t.Helper()
	if notices := a.notices(); len(notices) != 0 {
		a.t.Fatalf("%s the agent got the notices %q, want none", when, notices)
	}
}

func (a *waitingAgent) session() protocol.Session {
	a.t.Helper()
	return queriedSession(a.t, a.w.Client(), a.claude.id)
}

func supervisorNotices(t *testing.T, cli *client.Client, session string) []string {
	t.Helper()
	var notices []string
	for _, item := range readInbox(t, cli, session, 0).Items {
		if protocol.Deref(item.SourceID) == "attention-supervisor" {
			notices = append(notices, item.Content)
		}
	}
	return notices
}

func TestTheTwentyMinuteCheckNoticesOnlyAWaitTheSupervisorCallsStuck(t *testing.T) {
	t.Run("stuck", func(t *testing.T) {
		inWorldWithVerdicts(t, func(t *testing.T, w *world) {
			agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
			w.advance(19 * time.Minute)
			agent.noNotice("19 minutes into the wait")
			w.advance(time.Minute)
			notice := agent.noticeOnly("20 minutes into the wait", `Your background task "Deploy staging" (bdeploy) has run 20 min`)
			if !strings.HasPrefix(notice, waitNoticeHeader) || !strings.Contains(notice, "Check whether it can still finish") {
				t.Errorf("the 20-minute notice reads %q, want the supervisor's check", notice)
			}
			if turn := agent.session(); protocol.Deref(turn.TurnOwed) {
				t.Errorf("the notice opened the agent's turn: %+v", turn)
			}
		})
	})
	t.Run("quiet", func(t *testing.T) {
		inWorldWithVerdicts(t, func(t *testing.T, w *world) {
			agent := waitingOnADeploy(t, w, true, quietWaitAnswer)
			w.advance(20 * time.Minute)
			agent.noNotice("20 minutes into a wait the supervisor calls quiet")
		})
	})
}

func TestAWaitGetsAtMostThreeNoticesAndKeepingOnAfterTheLastOpensTheTurn(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
		w.advance(20 * time.Minute)
		agent.noticeOnly("at 20 minutes", "has run 20 min")
		w.advance(time.Minute)
		agent.answers("The deploy is on step 4 of 6. Keeping the wait.")
		w.advance(39 * time.Minute)
		agent.noticeOnly("at 60 minutes", "has run 1 h, and you have made no model request for 40 min.\n\nAt the last check you answered: \"The deploy is on step 4 of 6. Keeping the wait.\"")
		w.advance(time.Minute)
		agent.answers("Still on step 5 of 6. Keeping the wait.")
		w.advance(3*time.Hour - time.Minute)
		agent.noticeOnly("at 4 hours", "This is attn's last check of this wait.")
		if turn := agent.session(); protocol.Deref(turn.TurnOwed) {
			t.Fatalf("the agent's turn opened before it answered the last check: %+v", turn)
		}
		w.advance(time.Minute)
		agent.answers("Waiting on the staging deploy, which should end within the hour.")
		owed := agent.session()
		if !protocol.Deref(owed.TurnOwed) || owed.Attention == nil || owed.Attention.Decider != "rule:kept_waiting" || protocol.Deref(owed.Attention.Label) != "stuck wait" {
			t.Fatalf("after the agent kept waiting at the last check its session is %+v, want its turn open by rule:kept_waiting", owed)
		}
		if got := explainedVerdict(t, w, agent.claude.id); !strings.Contains(got, "rule:kept_waiting") {
			t.Errorf("state explain prints %q, want rule:kept_waiting", got)
		}
		w.advance(time.Hour)
		agent.noNotice("an hour after the last check")
	})
}

func TestANoticeWithNoModelRequestWithinFiveMinutesOpensTheTurn(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
		agent.ignoresRings()
		w.advance(20 * time.Minute)
		agent.noticeOnly("at 20 minutes", "has run 20 min")
		w.advance(noticeAnswerTime - time.Second)
		if turn := agent.session(); protocol.Deref(turn.TurnOwed) {
			t.Fatalf("the turn opened before the agent's 5 minutes were up: %+v", turn)
		}
		w.advance(time.Second)
		owed := agent.session()
		if !protocol.Deref(owed.TurnOwed) || owed.Attention == nil || owed.Attention.Decider != "rule:notice_unanswered" ||
			!strings.Contains(owed.Attention.Reason, "the supervisor's 20 min check") {
			t.Errorf("5 minutes after an unanswered notice the session is %+v, want its turn open by rule:notice_unanswered", owed)
		}
		if got := explainedVerdict(t, w, agent.claude.id); !strings.Contains(got, "rule:notice_unanswered") {
			t.Errorf("state explain prints %q, want rule:notice_unanswered", got)
		}
	})
}

func TestAStuckForegroundWorkingAgentOpensATurnWithItsVerdict(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion):
				task.Answer(stuckWaitAnswer)
			case task.JudgesATurn():
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Orders migration")
			}
		})
		app := w.TrustedApp()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "attention_supervisor", "true")
		agent := w.terminalClaude(t, app, "shop")
		if booted := queriedSession(t, agent.cli, agent.id); protocol.Deref(booted.TurnOwed) {
			settleFromApp(app, booted)
		}
		app.TypeLine(agent.id, "migrate the orders table")
		agent.term.ProgramStatus(pty.ProgramWorking)
		w.advance(20 * time.Minute)

		owed := queriedSession(t, agent.cli, agent.id)
		if owed.State != protocol.SessionStateWorking || !protocol.Deref(owed.TurnOwed) || owed.Attention == nil ||
			owed.Attention.Verdict != "open" || protocol.Deref(owed.Attention.Label) != "stuck wait" ||
			owed.Attention.Decider != "headless/claude-sonnet-fake" {
			t.Fatalf("20 minutes into a stuck foreground tool the session is %+v (attention %+v), want working with turn_owed and the open verdict", owed, owed.Attention)
		}
	})
}

func TestABackgroundParkedWorkingAgentOpensATurnWhenUnansweredOrKeptWaiting(t *testing.T) {
	parkedWaiting := func(t *testing.T, w *world, elapsedAnswer string) *waitingAgent {
		t.Helper()
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion) && strings.Contains(task.Prompt, `"checkpoint": "elapsed_`):
				task.Answer(elapsedAnswer)
			case strings.Contains(task.Prompt, supervisorQuestion):
				task.Answer(quietWaitAnswer)
			case task.JudgesATurn():
				task.Answer(`{"verdict":"PARKED"}`)
			default:
				task.Answer("Deploy work")
			}
		})
		app, cli := w.TrustedApp(), w.Client()
		setSetting(t, app, "queue_mode_enabled", "true")
		setSetting(t, app, "attention_supervisor", "true")
		registerSessions(t, w, cli, "peer")
		claude := w.terminalClaude(t, app, "shop")
		claude.term.OnSubmit(func(prompt string) {
			claude.term.Heartbeat("busy", "Claude Code")
			claude.term.AwaitReportsApplied(t)
			claude.take(prompt)
		})
		if booted := queriedSession(t, claude.cli, claude.id); protocol.Deref(booted.TurnOwed) {
			settleFromApp(app, booted)
		}
		deploy := protocol.BackgroundTask{ID: protocol.Ptr("bdeploy"), Kind: protocol.Ptr("shell"),
			Description: protocol.Ptr("Deploy staging"), Command: protocol.Ptr("./deploy.sh staging"), Wakes: protocol.Ptr(protocol.BackgroundTaskWakeExit)}
		sendAgentMessage(t, cli, "peer", claude.id, "deploy staging")
		w.advance(0)
		agent := &waitingAgent{t: t, w: w, app: app, claude: claude, deploy: deploy, rings: claude.promptsContaining(inboxDoorbell)}
		readInbox(t, cli, claude.id, 0)
		w.settle()
		claude.transcript.Answer("Started the staging deploy in the background; I'll report when it ends.")
		claude.term.Heartbeat("not_busy", "Claude Code")
		claude.stop(client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{deploy}})
		w.settle()
		if err := claude.cli.RecordNotification(protocol.TerminalID(claude.self), protocol.HookTurnPromptIdle, "Claude is waiting for your input"); err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		parked := agent.session()
		if parked.State != protocol.SessionStateWorking || protocol.Deref(parked.StateReason) != "background_parked" {
			t.Fatalf("after the parked stop the session is %s (%s), want working (background_parked)", parked.State, protocol.Deref(parked.StateReason))
		}
		return agent
	}
	parkAnswer := func(a *waitingAgent, text string) {
		a.t.Helper()
		rings := a.claude.promptsContaining(inboxDoorbell)
		if rings <= a.rings {
			a.t.Fatalf("the agent took the prompts %q, want a doorbell for the notice", a.claude.prompts())
		}
		a.rings = rings
		a.claude.cli = a.w.Client()
		a.w.settle()
		a.claude.transcript.Answer(text)
		a.claude.term.Heartbeat("not_busy", "Claude Code")
		a.claude.stop(client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{a.deploy}})
		a.w.settle()
		if err := a.claude.cli.RecordNotification(protocol.TerminalID(a.claude.self), protocol.HookTurnPromptIdle, "Claude is waiting for your input"); err != nil {
			a.t.Fatal(err)
		}
		a.w.advance(0)
	}

	t.Run("unanswered notice while background_parked", func(t *testing.T) {
		inWorldWithVerdicts(t, func(t *testing.T, w *world) {
			agent := parkedWaiting(t, w, stuckWaitAnswer)
			agent.ignoresRings()
			w.advance(20 * time.Minute)
			agent.noticeOnly("at 20 minutes", "has run 20 min")
			w.advance(noticeAnswerTime)
			owed := agent.session()
			if owed.State != protocol.SessionStateWorking || protocol.Deref(owed.StateReason) != "background_parked" ||
				!protocol.Deref(owed.TurnOwed) || owed.Attention == nil || owed.Attention.Decider != "rule:notice_unanswered" {
				t.Fatalf("5 minutes after an unanswered notice the parked agent is %+v (attention %+v), want working/background_parked with turn_owed by rule:notice_unanswered", owed, owed.Attention)
			}
			if got := explainedVerdict(t, w, agent.claude.id); !strings.Contains(got, "rule:notice_unanswered") {
				t.Errorf("state explain prints %q, want rule:notice_unanswered", got)
			}
		})
	})

	t.Run("kept waiting after 4h check while background_parked", func(t *testing.T) {
		const pastParkedWindow = 31 * time.Minute
		inWorldWithVerdicts(t, func(t *testing.T, w *world) {
			agent := parkedWaiting(t, w, stuckWaitAnswer)
			w.advance(20 * time.Minute)
			agent.noticeOnly("at 20 minutes", "has run 20 min")
			w.advance(time.Minute)
			parkAnswer(agent, "Deploy is on step 4 of 6; still waiting.")
			w.advance(pastParkedWindow)
			w.advance(39*time.Minute - pastParkedWindow)
			agent.noticeOnly("at 60 minutes", "has run 1 h")
			w.advance(time.Minute)
			parkAnswer(agent, "Still on step 5 of 6; still waiting.")
			w.advance(pastParkedWindow)
			w.advance(3*time.Hour - time.Minute - pastParkedWindow)
			agent.noticeOnly("at 4 hours", "This is attn's last check of this wait.")
			w.advance(time.Minute)
			parkAnswer(agent, "Still waiting on the staging deploy.")

			for _, when := range []string{"after keeping the wait at 4h", "after a second report of the same stop"} {
				owed := agent.session()
				if owed.State != protocol.SessionStateWorking || protocol.Deref(owed.StateReason) != "background_parked" ||
					!protocol.Deref(owed.TurnOwed) || owed.Attention == nil || owed.Attention.Decider != "rule:kept_waiting" ||
					protocol.Deref(owed.Attention.Label) != "stuck wait" {
					t.Fatalf("%s the parked agent is %+v (attention %+v), want working/background_parked with turn_owed by rule:kept_waiting", when, owed, owed.Attention)
				}
				agent.claude.stop(client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{agent.deploy}})
				for range 10 {
					w.advance(time.Second)
				}
			}
			if got := explainedVerdict(t, w, agent.claude.id); !strings.Contains(got, "rule:kept_waiting") {
				t.Errorf("state explain prints %q, want rule:kept_waiting", got)
			}
		})
	})
}

func TestNoNoticeGoesOutInTheFiveMinutesAfterADaemonStart(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, true, quietWaitAnswer)
		w.advance(57 * time.Minute)
		agent.restart()
		w.advance(3 * time.Minute)
		agent.stopsWaiting("Still waiting on the staging deploy.")
		settleFromApp(agent.app, agent.session())
		agent.noNotice("at the 60-minute mark, 3 minutes after a restart")
		w.advance(2 * time.Minute)
		agent.noticeOnly("5 minutes after the restart", `"Deploy staging" (bdeploy) has run 1 h 2 min`)
	})
}

func TestAWaitNoticeAnsweredBeforeARestartStaysAnsweredAfterIt(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, true, stuckWaitAnswer)
		w.advance(20 * time.Minute)
		agent.noticeOnly("at 20 minutes", "has run 20 min")
		w.advance(time.Minute)
		agent.answers("The deploy is on step 4 of 6. Keeping the wait.")
		w.advance(10 * time.Minute)
		agent.restart()
		w.advance(28 * time.Minute)
		agent.noNotice("a minute before the 60-minute check, after a restart")
		w.advance(time.Minute)
		agent.noticeOnly("at the 60-minute check after a restart", "has run 1 h, and you have made no model request for 40 min.\n\nAt the last check you answered: \"The deploy is on step 4 of 6. Keeping the wait.\"")
		if turn := agent.session(); protocol.Deref(turn.TurnOwed) {
			t.Errorf("the restart opened the turn of an agent that answered its notice: %+v", turn)
		}
	})
}

func TestWithTheSupervisorOffAWaitNoticeIsLoggedAndNotSent(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		agent := waitingOnADeploy(t, w, false, quietWaitAnswer)
		w.advance(20 * time.Minute)
		w.advance(40 * time.Minute)
		w.advance(noticeAnswerTime)
		agent.noNotice("with the supervisor off")
		if turn := agent.session(); protocol.Deref(turn.TurnOwed) {
			t.Errorf("with the supervisor off the turn opened: %+v", turn)
		}
		w.stack.AwaitLogged("would send session:" + agent.claude.id + " this notice")
		w.stack.AwaitLogged("(bdeploy) has run 1 h")
	})
}

type delegateWorld struct {
	t        *testing.T
	w        *world
	app      *testworld.Peer
	cli      *client.Client
	delegate string
	stake    string
	agent    *fakeagent.Run
}

const openDelegateAnswer = `{"verdict":"OPEN","label":"unread report","reason":"the migration landed and only this session reports it"}`

func delegateStopsQuietly(t *testing.T, supervisor bool, role string, answer string) *delegateWorld {
	t.Helper()
	return delegateOfStopsQuietly(t, supervisor, role, answer, func(w *world, _ *testworld.Peer, cli *client.Client) (string, string) {
		return "caller", registerDelegationCaller(t, w, cli, "caller")
	})
}

func turnRolesOn(t *testing.T, app *testworld.Peer) {
	t.Helper()
	preferences := *loadDelegationPreferences(app).Preferences
	preferences.Enabled, preferences.WorkflowSkillEnabled, preferences.Roles = true, true, loadDelegationPreferences(app).Templates
	if saved := addAttnDelegationRoles(app, preferences); !saved.Success {
		t.Fatalf("adding attn's roles: %+v", saved)
	}
}

// delegateOfStopsQuietly has the session that dispatcher starts delegate, and answers with the folder it works in.
func delegateOfStopsQuietly(t *testing.T, supervisor bool, role, answer string, dispatcher func(*world, *testworld.Peer, *client.Client) (session, cwd string)) *delegateWorld {
	t.Helper()
	w := newTitlingWorld(t, fakeagent.Claude)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, supervisorQuestion):
			task.Answer(answer)
		case task.JudgesATurn():
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Migration")
		}
	})
	app, cli := w.App(), w.Client()
	setSetting(t, app, "queue_mode_enabled", "true")
	if supervisor {
		setSetting(t, app, "attention_supervisor", "true")
	}
	registerSessions(t, w, cli, "reviewer")
	caller, cwd := dispatcher(w, app, cli)
	message := delegateFrom(caller, cwd, "Migrate the first table", fakeagent.Claude)
	if role != "" {
		turnRolesOn(t, app)
		message.Role = protocol.Ptr(role)
	}
	launched := w.NextLaunch()
	delegated, err := cli.Delegate(message)
	if err != nil {
		t.Fatal(err)
	}
	delegate := string(delegated.SessionID)
	agent := launched()
	agent.Prompted()
	working := testworld.AwaitSession(app, delegate, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	stopped := runEnds(w, app, agent, working, "Migrated the first table.")
	if protocol.Deref(stopped.TurnOwed) {
		stopped = settleFromApp(app, stopped)
	}
	working, _ = notificationRunStarts(t, app, cli, agent, delegate, stopped, "the review is in")
	if quiet := runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it."); protocol.Deref(quiet.TurnOwed) {
		t.Fatalf("the delegate's quiet stop opened a turn: %+v", quiet)
	}
	w.awaitTimer(daemon.AttentionStopTimer)
	return &delegateWorld{t: t, w: w, app: app, cli: cli, delegate: delegate, stake: delegated.SeedID, agent: agent}
}

func (d *delegateWorld) judged() {
	d.w.advance(attentionStopWait)
}

func (d *delegateWorld) turnOwed() bool {
	return protocol.Deref(queriedSession(d.t, d.cli, d.delegate).TurnOwed)
}

func TestTheSupervisorAsksALiveDispatcherBeforeItOpensItsDelegatesTurn(t *testing.T) {
	d := delegateStopsQuietly(t, true, "", openDelegateAnswer)
	d.judged()
	notices := supervisorNotices(t, d.cli, "caller")
	name := queriedSession(t, d.cli, d.delegate).Label
	says := "needs the user now. Its reason: the migration landed and only this session reports it"
	if len(notices) != 1 || !strings.Contains(notices[0], "your delegate "+name+" (") || !strings.Contains(notices[0], says) {
		t.Fatalf("the dispatcher got the notices %q, want one naming %q and saying it %s", notices, name, says)
	}
	if d.turnOwed() {
		t.Fatalf("the open verdict opened the delegate's turn before its dispatcher answered")
	}
	d.w.awaitTimer(daemon.AttentionNoticeTimer)
	d.w.advance(noticeAnswerTime)
	owed := testworld.AwaitSession(d.app, d.delegate, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
	if owed.Attention.Decider != "rule:dispatcher_silent" || !strings.Contains(owed.Attention.Reason, "its dispatcher made no model request") {
		t.Errorf("5 minutes after the dispatcher's notice the delegate carries %+v, want its turn open by rule:dispatcher_silent", owed.Attention)
	}
	if got := explainedVerdict(t, d.w, d.delegate); !strings.Contains(got, "rule:dispatcher_silent") {
		t.Errorf("state explain prints %q, want rule:dispatcher_silent", got)
	}
}

func TestWhatTheSupervisorSeesOfABotsWorkerGoesToTheChatThatStartedItAndNeverToTheUser(t *testing.T) {
	startsIn2000(t)
	const asksUserAnswer = `{"verdict":"OPEN","label":"asks you","reason":"the migration landed and only this session reports it"}`
	for _, tc := range []struct {
		name, role, answer string
		// under is the role of the worker that starts the judged one, when the bot does not start it itself.
		under       string
		underCloses bool
		// ofRoutine has a routine of the bot start the work, in its own chat.
		ofRoutine bool
	}{
		{name: "a Builder", role: "builder", answer: openDelegateAnswer},
		{name: "a Pathfinder", role: "pathfinder", answer: openDelegateAnswer},
		{name: "an Orchestrator", role: "orchestrator", answer: openDelegateAnswer},
		{name: "a worker that asks the user", role: "builder", answer: asksUserAnswer},
		{name: "a worker of an Orchestrator that is awake and does nothing", role: "builder", answer: openDelegateAnswer, under: "orchestrator"},
		{name: "a worker of an Orchestrator that has closed", role: "pathfinder", answer: openDelegateAnswer, under: "orchestrator", underCloses: true},
		{name: "a routine's Builder", role: "builder", answer: openDelegateAnswer, ofRoutine: true},
		{name: "a worker of a routine's Orchestrator that does nothing", role: "builder", answer: openDelegateAnswer, under: "orchestrator", ofRoutine: true},
		{name: "a worker of a routine's Orchestrator that has closed", role: "pathfinder", answer: openDelegateAnswer, under: "orchestrator", underCloses: true, ofRoutine: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var starter, bot, orchestrator string
			d := delegateOfStopsQuietly(t, true, tc.role, tc.answer, func(w *world, app *testworld.Peer, cli *client.Client) (string, string) {
				_, _, made := idleBot(t, w, fakeagent.Claude)
				starter = string(made.SessionID)
				cwd := registerDelegationCaller(t, w, cli, "shop")
				if tc.ofRoutine {
					r := &routineWorld{world: w, t: t, app: app, cli: cli, bot: made}
					rent := r.hourly("Rent check", "Check the rent.")
					r.run("Rent check")
					r.awaitOutcome(rent.ID, "no_reply")
					bot, starter = starter, string(r.chatOf(rent.ID))
				}
				if tc.under == "" {
					return starter, cwd
				}
				turnRolesOn(t, app)
				message := delegateFrom(starter, cwd, "Run the migration", fakeagent.Claude)
				message.Role = protocol.Ptr(tc.under)
				launched := w.NextLaunch()
				delegated, err := cli.Delegate(message)
				if err != nil {
					t.Fatal(err)
				}
				orchestrator = string(delegated.SessionID)
				launched().Prompted()
				return orchestrator, cwd
			})
			hears, other := starter, orchestrator
			switch {
			case tc.underCloses:
				closeSessions(t, d.app, orchestrator)
				awaitClosed(d.app, orchestrator)
				other = ""
			case tc.under != "":
				hears, other = orchestrator, starter
			}
			d.judged()
			says := "needs the user now. Its reason: the migration landed and only this session reports it"
			if notices := supervisorNotices(t, d.cli, hears); len(notices) != 1 || !strings.Contains(notices[0], says) {
				t.Fatalf("the agent that oversees the worker got the notices %q, want one saying it %s", notices, says)
			} else if strings.Contains(notices[0], "for the user.") || strings.Contains(notices[0], "in the next 5 minutes") {
				t.Errorf("the notice %q says that attn takes the worker to the user", notices[0])
			}
			if other != "" {
				if notices := supervisorNotices(t, d.cli, other); len(notices) != 0 {
					t.Errorf("another agent got the notices %q", notices)
				}
			}
			d.w.awaitTimer(daemon.AttentionNoticeTimer)
			d.w.advance(noticeAnswerTime)
			if hears != starter {
				name := queriedSession(t, d.cli, d.delegate).Label
				if notices := supervisorNotices(t, d.cli, starter); !slices.ContainsFunc(notices, func(notice string) bool {
					return strings.Contains(notice, "your delegate "+name+" (") && strings.Contains(notice, says)
				}) {
					t.Fatalf("after the Orchestrator's silence the chat above got the notices %q, want one on %q saying it %s", notices, name, says)
				}
				d.w.awaitTimer(daemon.AttentionNoticeTimer)
				d.w.advance(noticeAnswerTime)
			}
			if tc.ofRoutine {
				if mail := readInbox(t, d.cli, bot, 0).Items; len(mail) != 0 {
					t.Errorf("the bot's own chat got %q, want nothing of a routine's worker", inboxContents(mail))
				}
			}
			if n := surfacedTurns(t, d.w, d.delegate); n != 0 || d.turnOwed() {
				t.Errorf("the worker's turn was opened to the user %d times", n)
			}
		})
	}
}

func TestADispatcherThatActsOnTheNoticeLeavesTheDelegatesTurnClosed(t *testing.T) {
	t.Run("it closes the delegate", func(t *testing.T) {
		d := delegateStopsQuietly(t, true, "", openDelegateAnswer)
		d.judged()
		if notices := supervisorNotices(t, d.cli, "caller"); len(notices) != 1 {
			t.Fatalf("the dispatcher got the notices %q, want one", notices)
		}
		d.w.awaitTimer(daemon.AttentionNoticeTimer)
		if _, err := d.cli.AgentClose(d.delegate, "caller", "migration done"); err != nil {
			t.Fatal(err)
		}
		awaitClosed(d.app, d.delegate)
		d.w.advance(noticeAnswerTime)
		if n := surfacedTurns(t, d.w, d.delegate); n != 0 {
			t.Errorf("the closed delegate's turn was surfaced %d times", n)
		}
	})
	t.Run("it makes a model request", func(t *testing.T) {
		d := delegateStopsQuietly(t, true, "", openDelegateAnswer)
		d.judged()
		if notices := supervisorNotices(t, d.cli, "caller"); len(notices) != 1 {
			t.Fatalf("the dispatcher got the notices %q, want one", notices)
		}
		d.w.awaitTimer(daemon.AttentionNoticeTimer)
		d.w.advance(time.Minute)
		if err := d.cli.UpdateStateFromHookEvidence(protocol.TerminalID(d.w.Terminal("caller")), protocol.StateWorking, "", "user_prompt_submit", "the delegate's report is in hand; leaving it"); err != nil {
			t.Fatal(err)
		}
		d.w.advance(noticeAnswerTime - time.Minute)
		if d.turnOwed() {
			t.Errorf("the delegate's turn opened although its dispatcher answered the notice")
		}
	})
	t.Run("the delegate starts working", func(t *testing.T) {
		d := delegateStopsQuietly(t, true, "", openDelegateAnswer)
		d.judged()
		if notices := supervisorNotices(t, d.cli, "caller"); len(notices) != 1 {
			t.Fatalf("the dispatcher got the notices %q, want one", notices)
		}
		d.w.awaitTimer(daemon.AttentionNoticeTimer)
		d.app.TypeLine(d.delegate, "keep going on the second table")
		d.agent.Prompted()
		testworld.AwaitSession(d.app, d.delegate, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		d.w.advance(noticeAnswerTime)
		if working := queriedSession(t, d.cli, d.delegate); protocol.Deref(working.TurnOwed) || working.Attention != nil {
			t.Errorf("a silent dispatcher opened a stale turn on a working delegate: %+v (attention %+v)", working, working.Attention)
		}
		if got := explainedVerdict(t, d.w, d.delegate); strings.Contains(got, "rule:dispatcher_silent") {
			t.Errorf("state explain was overwritten with %q for a working delegate", got)
		}
	})
}

func TestADelegateWithNoLiveDispatcherGetsTheVerdictsActionAtOnce(t *testing.T) {
	for _, tc := range []struct {
		name   string
		role   string
		before func(*testing.T, *delegateWorld)
	}{
		{name: "its result goes to the user", role: "pathfinder"},
		{name: "its dispatcher is gone", before: func(t *testing.T, d *delegateWorld) { closeSession(t, d.cli, "caller", "done for the day") }},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d := delegateStopsQuietly(t, true, tc.role, openDelegateAnswer)
			if tc.before != nil {
				tc.before(t, d)
			}
			d.judged()
			owed := testworld.AwaitSession(d.app, d.delegate, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
			if owed.Attention.Decider != "headless/claude-sonnet-fake" {
				t.Errorf("the delegate's turn carries %+v, want the verdict itself", owed.Attention)
			}
		})
	}
}

func TestADelegateThatAsksTheUserOpensItsTurnWithoutAskingItsDispatcher(t *testing.T) {
	const asksUserAnswer = `{"verdict":"OPEN","label":"asks you","reason":"the delegate needs the user to sign in"}`
	t.Run("it opened an ask", func(t *testing.T) {
		w := newTitlingWorld(t, fakeagent.Claude)
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			switch {
			case strings.Contains(task.Prompt, supervisorQuestion):
				t.Errorf("the supervisor asked a model although rule:ask_open applies: %q", task.Prompt)
				task.Answer(openDelegateAnswer)
			case task.JudgesATurn():
				task.Answer(`{"verdict":"DONE"}`)
			default:
				task.Answer("Migration")
			}
		})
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
		if _, err := cli.AskOpen(protocol.SessionID(delegate), delegated.SeedID, cacheAsk, "", cwd); err != nil {
			t.Fatal(err)
		}
		if quiet := runEnds(w, app, agent, working, "Waiting on your answer in the ask queue."); protocol.Deref(quiet.TurnOwed) {
			t.Fatalf("the delegate's quiet stop opened a turn: %+v", quiet)
		}
		w.awaitTimer(daemon.AttentionStopTimer)
		w.advance(attentionStopWait)

		owed := testworld.AwaitSession(app, delegate, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
		if owed.Attention.Decider != "rule:ask_open" || protocol.Deref(owed.Attention.Label) != string(attention.LabelAsksYou) {
			t.Errorf("the delegate's turn carries %+v, want rule:ask_open (%s)", owed.Attention, attention.LabelAsksYou)
		}
		if notices := supervisorNotices(t, cli, "caller"); len(notices) != 0 {
			t.Errorf("the dispatcher got notices %q for a delegate that opened an ask", notices)
		}
	})
	t.Run("the supervisor judged it asks you", func(t *testing.T) {
		d := delegateStopsQuietly(t, true, "", asksUserAnswer)
		d.judged()
		owed := testworld.AwaitSession(d.app, d.delegate, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Attention != nil })
		if owed.Attention.Decider != "headless/claude-sonnet-fake" || protocol.Deref(owed.Attention.Label) != string(attention.LabelAsksYou) {
			t.Errorf("the delegate's turn carries %+v, want the model's asks you verdict directly", owed.Attention)
		}
		if notices := supervisorNotices(t, d.cli, "caller"); len(notices) != 0 {
			t.Errorf("the dispatcher got notices %q for a delegate that asks the user", notices)
		}
	})
}

func TestADelegateWhoseTurnIsOwedSendsItsDispatcherNoNoticeWhileItWaits(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, supervisorQuestion):
			task.Answer(stuckWaitAnswer)
		case task.JudgesATurn():
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Migration")
		}
	})
	app, cli := w.App(), w.Client()
	setSetting(t, app, "queue_mode_enabled", "true")
	setSetting(t, app, "attention_supervisor", "true")
	cwd := registerDelegationCaller(t, w, cli, "caller")
	delegated, err := cli.Delegate(delegateFrom("caller", cwd, "Migrate the first table", fakeagent.Claude))
	if err != nil {
		t.Fatal(err)
	}
	delegate := string(delegated.SessionID)
	agent := w.Launched(delegate)
	agent.Prompted()
	working := testworld.AwaitSession(app, delegate, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.LaunchBackgroundShell("bdeploy", "Deploy staging", "./deploy.sh staging")
	if owed := runEnds(w, app, agent, working, "Started the staging deploy; I'll report when it ends."); !protocol.Deref(owed.TurnOwed) {
		t.Fatalf("the delegate's stop left %+v, want its turn owed to the user", owed)
	}
	w.awaitTimer(daemon.AttentionElapsedTimer)
	w.advance(time.Hour + noticeAnswerTime)
	if notices := supervisorNotices(t, cli, "caller"); len(notices) != 0 {
		t.Errorf("an hour into the wait of a delegate the user already owes a turn, its dispatcher got the notices %q", notices)
	}
}

type terminalDelegation struct {
	t          *testing.T
	w          *world
	app        *testworld.Peer
	cli        *client.Client
	dispatcher *terminalClaude
	delegate   *terminalClaude
	stake      string
}

func terminalDelegateStopsQuietly(t *testing.T, w *world) *terminalDelegation {
	t.Helper()
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, supervisorQuestion):
			task.Answer(openDelegateAnswer)
		case task.JudgesATurn():
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Migration")
		}
	})
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "queue_mode_enabled", "true")
	setSetting(t, app, "attention_supervisor", "true")
	registerSessions(t, w, cli, "reviewer")
	dispatcher := w.terminalClaude(t, app, "caller")
	if booted := queriedSession(t, cli, dispatcher.id); protocol.Deref(booted.TurnOwed) {
		settleFromApp(app, booted)
	}
	dispatcher.take("delegate the table migration")
	request := delegateFrom(dispatcher.id, w.Path("worker"), "Migrate the first table", fakeagent.Claude)
	request.RequestID = "dispatcher-deadline"
	if err := os.MkdirAll(w.Path("worker"), 0o755); err != nil {
		t.Fatal(err)
	}
	accepted, err := cli.StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	w.advance(0)
	delegate := w.bootTerminalClaude(t, string(accepted.SessionID))
	delegate.reply("Migrated the first table. <!-- attn:state=idle -->")
	delegated, err := cli.Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	dispatcher.reply("Delegated the migration. <!-- attn:state=idle -->")
	for _, id := range []string{dispatcher.id, delegate.id} {
		if stopped := queriedSession(t, cli, id); protocol.Deref(stopped.TurnOwed) {
			settleFromApp(app, stopped)
		}
	}
	sendAgentMessage(t, cli, "reviewer", delegate.id, "the review is in")
	delegate.tookDoorbells(1)
	readInbox(t, cli, delegate.id, 0)
	delegate.reply("The review found one bug, so I fixed it and landed it. <!-- attn:state=idle -->")
	if quiet := queriedSession(t, cli, delegate.id); protocol.Deref(quiet.TurnOwed) {
		t.Fatalf("the delegate's quiet stop opened a turn: %+v", quiet)
	}
	dispatcher.term.OnSubmit(func(string) {})
	return &terminalDelegation{t: t, w: w, app: app, cli: cli, dispatcher: dispatcher, delegate: delegate, stake: delegated.SeedID}
}

func (d *terminalDelegation) noticesTheDispatcher() {
	d.t.Helper()
	d.w.advance(attentionStopWait)
	if notices := supervisorNotices(d.t, d.cli, d.dispatcher.id); len(notices) != 1 || !strings.Contains(notices[0], "needs the user now") {
		d.t.Fatalf("15 minutes after the delegate's quiet stop its dispatcher got the notices %q, want one", notices)
	}
	if d.turnOwed() {
		d.t.Fatalf("the delegate's turn opened before its dispatcher's 5 minutes ran out")
	}
}

func (d *terminalDelegation) restart() {
	d.t.Helper()
	d.w.restart()
	d.reconnect()
}

func (d *terminalDelegation) reconnect() {
	d.app, d.cli = d.w.TrustedApp(), d.w.Client()
	d.dispatcher.cli, d.delegate.cli = d.cli, d.cli
}

func (d *terminalDelegation) dispatcherMakesAModelRequest() {
	d.t.Helper()
	d.dispatcher.take("the delegate's report is in hand; leaving it")
	d.w.settle()
}

func (d *terminalDelegation) turnOwed() bool {
	d.t.Helper()
	return protocol.Deref(queriedSession(d.t, d.cli, d.delegate.id).TurnOwed)
}

func (d *terminalDelegation) turnOpenedByTheDispatchersSilence(when string) {
	d.t.Helper()
	owed := queriedSession(d.t, d.cli, d.delegate.id)
	if !protocol.Deref(owed.TurnOwed) || owed.Attention == nil || owed.Attention.Decider != "rule:dispatcher_silent" {
		d.t.Errorf("%s the delegate is %+v with attention %+v, want its turn open by rule:dispatcher_silent", when, owed, owed.Attention)
	}
}

func TestADispatchersSilenceAcrossARestartOpensTheDelegatesTurnOnceTheStartHoldEnds(t *testing.T) {
	for _, tc := range []struct {
		name string
		down func(*terminalDelegation)
	}{
		{name: "it restarts inside the window", down: func(d *terminalDelegation) { d.restart() }},
		{name: "it is down past the deadline", down: func(d *terminalDelegation) {
			d.w.stop()
			d.w.advance(10 * time.Minute)
			d.w.start()
			d.reconnect()
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorldWithVerdicts(t, func(t *testing.T, w *world) {
				d := terminalDelegateStopsQuietly(t, w)
				d.noticesTheDispatcher()
				w.advance(2 * time.Minute)
				tc.down(d)
				w.advance(noticeAnswerTime - time.Second)
				if d.turnOwed() {
					t.Fatalf("a second before the start hold ended the delegate's turn is open")
				}
				w.advance(time.Second)
				d.turnOpenedByTheDispatchersSilence("5 minutes after a start, past the dispatcher's deadline,")
			})
		})
	}
}

func TestADispatcherThatClosesInsideItsWindowLeavesTheDelegatesTurnToItsSilence(t *testing.T) {
	for _, tc := range []struct {
		name    string
		restart bool
		opensIn time.Duration
	}{
		{name: "without a restart", opensIn: noticeAnswerTime - time.Minute},
		{name: "across a restart", restart: true, opensIn: noticeAnswerTime},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorldWithVerdicts(t, func(t *testing.T, w *world) {
				d := terminalDelegateStopsQuietly(t, w)
				d.noticesTheDispatcher()
				w.advance(time.Minute)
				closeSession(t, d.cli, d.dispatcher.id, "done for the day")
				awaitClosed(d.app, d.dispatcher.id)
				if tc.restart {
					d.restart()
				}
				w.advance(tc.opensIn - time.Second)
				if d.turnOwed() {
					t.Fatalf("a second before its deadline the delegate's turn is open")
				}
				w.advance(time.Second)
				d.turnOpenedByTheDispatchersSilence("at the deadline of a dispatcher that closed inside its window")
			})
		})
	}
}

func TestADispatcherThatAnswersAroundARestartLeavesTheDelegatesTurnClosed(t *testing.T) {
	t.Run("it answers before the restart", func(t *testing.T) {
		inWorldWithVerdicts(t, func(t *testing.T, w *world) {
			d := terminalDelegateStopsQuietly(t, w)
			d.noticesTheDispatcher()
			w.advance(time.Minute)
			d.dispatcherMakesAModelRequest()
			w.advance(time.Minute)
			d.restart()
			w.advance(noticeAnswerTime)
			if d.turnOwed() {
				t.Errorf("the delegate's turn opened after a restart although its dispatcher answered the notice before it")
			}
		})
	})
	t.Run("it answers after the restart", func(t *testing.T) {
		inWorldWithVerdicts(t, func(t *testing.T, w *world) {
			d := terminalDelegateStopsQuietly(t, w)
			d.noticesTheDispatcher()
			w.advance(2 * time.Minute)
			d.restart()
			w.advance(time.Minute)
			d.dispatcherMakesAModelRequest()
			w.advance(noticeAnswerTime)
			if d.turnOwed() {
				t.Errorf("the delegate's turn opened although its dispatcher answered the notice after a restart")
			}
		})
	})
}

func TestADelegateClosedInItsDispatchersWindowStaysClosedAcrossARestart(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		d := terminalDelegateStopsQuietly(t, w)
		d.noticesTheDispatcher()
		w.advance(time.Minute)
		if _, err := d.cli.AgentClose(d.delegate.id, protocol.SessionID(d.dispatcher.id), "migration done"); err != nil {
			t.Fatal(err)
		}
		awaitClosed(d.app, d.delegate.id)
		d.restart()
		w.advance(noticeAnswerTime)
		if n := surfacedTurns(t, w, d.delegate.id); n != 0 {
			t.Errorf("the delegate closed in its dispatcher's window had its turn surfaced %d times across a restart", n)
		}
	})
}

func TestADelegatesTurnOpenedByItsDispatchersSilenceAndSettledStaysSettledAcrossARestart(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		d := terminalDelegateStopsQuietly(t, w)
		d.noticesTheDispatcher()
		w.advance(noticeAnswerTime)
		d.turnOpenedByTheDispatchersSilence("5 minutes after the notice")
		settleFromApp(d.app, queriedSession(t, d.cli, d.delegate.id))
		w.advance(time.Minute)
		d.restart()
		w.advance(noticeAnswerTime)
		if d.turnOwed() {
			t.Errorf("a restart reopened the delegate's turn that its dispatcher's silence opened and the user settled")
		}
		if got := explainedVerdict(t, w, d.delegate.id); !strings.Contains(got, "rule:dispatcher_silent") {
			t.Errorf("after the restart state explain prints %q, want rule:dispatcher_silent", got)
		}
	})
}
