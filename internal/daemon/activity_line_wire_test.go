package daemon_test

import (
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTheActivityLineSaysWhatTheAgentDidSinceTheLastLineWhileTheUserWatches(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "activity.enabled", "true")
	setSetting(t, app, "activity.config", `{"agent":"claude"}`)
	session, agent := spawnActivitySession(w, app)

	activityTurn(t, w, app, agent, session, "read the plan", "I read the plan.")
	if status := activityStatus(t, cli); status.PresenceTier != "away" {
		t.Fatalf("with nobody reporting presence the tier is %q, want away", status.PresenceTier)
	}
	if task, ok := activityTask(app, session); ok {
		t.Fatalf("a turn ended while nobody watched queued activity task %+v", task)
	}

	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
	activityTurn(t, w, app, agent, session, "start on the tests", "Starting on the tests.")
	task := w.HeadlessTask()
	if task.Harness != fakeagent.Claude || task.Model != "claude-haiku-fake" || task.Effort != "" {
		t.Errorf("the activity task ran %s %q at effort %q, want Claude's default claude-haiku-fake", task.Harness, task.Model, task.Effort)
	}
	if !strings.Contains(task.Prompt, "Starting on the tests.") {
		t.Errorf("the activity prompt %q, want the first watched turn's output", task.Prompt)
	}
	task.Answer("Starting on the tests.")
	awaitActivity(app, session, "Starting on the tests")

	activityTurn(t, w, app, agent, session, "run the frontend tests", "The frontend suite is running.")
	task = w.HeadlessTask()
	if !strings.Contains(task.Prompt, "The frontend suite is running.") || strings.Contains(task.Prompt, "Starting on the tests.") || strings.Contains(task.Prompt, "I read the plan.") {
		t.Errorf("the activity prompt %q, want only the output since the line was last updated", task.Prompt)
	}
	task.Answer("Running the frontend test suite.")
	awaitActivity(app, session, "Running the frontend test suite")
	status := activityStatus(t, cli)
	if status.PresenceTier != "watching" || !status.Enabled || status.Error != nil || len(status.Sessions) != 1 ||
		protocol.Deref(status.Sessions[0].Activity) != "Running the frontend test suite" || status.Sessions[0].ActivityAt == nil {
		t.Errorf("activity status = %+v, want the watching tier and the session's dated line", status)
	}

	setSetting(t, app, "activity.config", `{"agent":"codex"}`)
	activityTurn(t, w, app, agent, session, "fix the cart test", "The cart test passes now.")
	task = w.HeadlessTask()
	if task.Harness != fakeagent.Codex || task.Model != "gpt-6-luna" || task.Effort != "low" {
		t.Errorf("the activity task ran %s %q at effort %q, want Codex's default gpt-6-luna at low", task.Harness, task.Model, task.Effort)
	}
	if !strings.Contains(task.Prompt, "Running the frontend test suite") {
		t.Errorf("the activity prompt %q does not carry the previous line", task.Prompt)
	}
	task.Answer("Fixing the failing cart test")
	awaitActivity(app, session, "Fixing the failing cart test")

	activityTurn(t, w, app, agent, session, "run the whole suite", "The whole suite is running.")
	w.HeadlessTask().Fail("not logged in")
	awaitActivityTask(app, session, func(task protocol.Task) bool { return task.State == "failed" })
	if failed := activitySession(t, cli, session); !strings.Contains(protocol.Deref(failed.Error), "authentication failed") || protocol.Deref(failed.Activity) != "Fixing the failing cart test" {
		t.Errorf("activity status after a failed run = error %q beside line %q, want the failure beside the last good line", protocol.Deref(failed.Error), protocol.Deref(failed.Activity))
	}

	setSetting(t, app, "activity.config", `{"agent":"codex","model":"gpt-5.6","effort":"medium"}`)
	activityTurn(t, w, app, agent, session, "update the changelog", "Updated the changelog.")
	task = w.HeadlessTask()
	if task.Model != "gpt-5.6" || task.Effort != "medium" {
		t.Errorf("the activity task ran %q at effort %q, want the chosen gpt-5.6 at medium", task.Model, task.Effort)
	}
	task.Answer("  \n  ")
	awaitActivityTask(app, session, func(task protocol.Task) bool { return task.State == "done" })
	if line := protocol.Deref(activitySession(t, cli, session).Activity); line != "Fixing the failing cart test" {
		t.Errorf("after an empty answer the line is %q, want the previous one kept", line)
	}

	if err := cli.ClearSessionActivity(protocol.SessionID(session)); err != nil {
		t.Fatal(err)
	}
	if line := protocol.Deref(activitySession(t, cli, session).Activity); line != "" {
		t.Errorf("after clearing it the line is %q", line)
	}
}

func TestAnAppServerSessionsActivityLineSaysWhatItDidSinceTheLastLine(t *testing.T) {
	eachAppServer(t, func(t *testing.T, h fakeagent.Harness) {
		w := newTitlingWorld(t, h, fakeagent.Claude)
		app := w.App()
		setSetting(t, app, "activity.enabled", "true")
		setSetting(t, app, "activity.config", `{"agent":"claude"}`)
		app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
		session, view, server := appServerSession(t, w, app, h, func(m *protocol.SpawnSessionMessage) {
			m.Label = protocol.Ptr("checkout")
		})
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		serverActivityTurn(t, w, app, view, server, session, "start on the tests", "Starting on the tests.")
		task := w.HeadlessTask()
		if !strings.Contains(task.Prompt, "Starting on the tests.") {
			t.Errorf("first-turn activity prompt %q, want the first turn's output", task.Prompt)
		}
		task.Answer("Starting on the tests.")
		awaitActivity(app, session, "Starting on the tests")

		serverActivityTurn(t, w, app, view, server, session, "run the frontend tests", "The frontend suite is running.")
		task = w.HeadlessTask()
		if !strings.Contains(task.Prompt, "The frontend suite is running.") || strings.Contains(task.Prompt, "Starting on the tests.") {
			t.Errorf("the activity prompt %q, want only the output since the last line", task.Prompt)
		}
		task.Answer("Running the frontend test suite.")
		awaitActivity(app, session, "Running the frontend test suite")
	})
}

func TestANewSessionsFirstTurnGetsAnActivityLineOnEveryHarnessAndResumedSessionsStillReseed(t *testing.T) {
	t.Run("claude", func(t *testing.T) {
		w := newTitlingWorld(t, fakeagent.Claude)
		app := w.App()
		setSetting(t, app, "activity.enabled", "true")
		setSetting(t, app, "activity.config", `{"agent":"claude"}`)
		app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
		session, agent := spawnActivitySession(w, app)

		activityTurn(t, w, app, agent, session, "inspect the parser", "Found a bug in the parser.")
		task := w.HeadlessTask()
		if !strings.Contains(task.Prompt, "Found a bug in the parser.") {
			t.Errorf("Claude first-turn activity prompt = %q, want first turn output", task.Prompt)
		}
		task.Answer("Inspecting parser bug")
		awaitActivity(app, session, "Inspecting parser bug")
	})

	t.Run("codex", func(t *testing.T) {
		w := newTitlingWorld(t, fakeagent.Codex, fakeagent.Claude)
		app := w.App()
		setSetting(t, app, "activity.enabled", "true")
		setSetting(t, app, "activity.config", `{"agent":"claude"}`)
		app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
		session := w.Spawn(app, fakeagent.Codex, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			m.Label = protocol.Ptr("checkout")
		})
		agent := w.Launched(session)

		activityTurn(t, w, app, agent, session, "inspect the parser", "Found a bug in the parser.")
		task := w.HeadlessTask()
		if !strings.Contains(task.Prompt, "Found a bug in the parser.") {
			t.Errorf("Codex first-turn activity prompt = %q, want first turn output", task.Prompt)
		}
		task.Answer("Inspecting parser bug")
		awaitActivity(app, session, "Inspecting parser bug")
	})

	t.Run("app_server_regardless_of_startup_order", func(t *testing.T) {
		eachAppServer(t, func(t *testing.T, h fakeagent.Harness) {
			for _, watchBeforeSpawn := range []bool{true, false} {
				name := "watch_after_launch_idle"
				if watchBeforeSpawn {
					name = "watch_before_spawn"
				}
				t.Run(name, func(t *testing.T) {
					w := newTitlingWorld(t, h, fakeagent.Claude)
					app := w.App()
					setSetting(t, app, "activity.enabled", "true")
					setSetting(t, app, "activity.config", `{"agent":"claude"}`)
					if watchBeforeSpawn {
						app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
					}
					session, view, server := appServerSession(t, w, app, h, func(m *protocol.SpawnSessionMessage) {
						m.Label = protocol.Ptr("checkout")
					})
					testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
					if !watchBeforeSpawn {
						app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
					}
					serverActivityTurn(t, w, app, view, server, session, "inspect the parser", "Found a bug in the parser.")
					task := w.HeadlessTask()
					if !strings.Contains(task.Prompt, "Found a bug in the parser.") {
						t.Errorf("%s (%s) first-turn activity prompt = %q, want first turn output", h, name, task.Prompt)
					}
					task.Answer("Inspecting parser bug")
					awaitActivity(app, session, "Inspecting parser bug")
				})
			}
		})
	})

	t.Run("resumed_app_server_skips_pre_resume_history", func(t *testing.T) {
		eachAppServer(t, func(t *testing.T, h fakeagent.Harness) {
			w := newTitlingWorld(t, h, fakeagent.Claude)
			app := w.App()
			setSetting(t, app, "activity.enabled", "true")
			setSetting(t, app, "activity.config", `{"agent":"claude"}`)
			_, _, server := appServerSession(t, w, app, h, func(m *protocol.SpawnSessionMessage) {
				m.Label = protocol.Ptr("seed-server")
			})
			server.StartedElsewhere("earlier-activity", w.Path("shop"), "old work from yesterday")

			resume := protocol.SpawnSessionMessage{
				Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(uuid.NewString()), Agent: string(h),
				Cwd: w.Path("shop"), Label: protocol.Ptr("resumed"), ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
				ResumeSessionID: protocol.Ptr("earlier-activity"),
			}
			app.Send(resume)
			resumed := testworld.Await(app, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return r.ID == resume.ID })
			if !resumed.Success {
				t.Fatalf("resume earlier-activity: %s", protocol.Deref(resumed.Error))
			}
			session := string(resumed.ID)
			view := w.Launched(session)
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})

			serverActivityTurn(t, w, app, view, server, session, "first turn after resume", "Reseeded cleanly.")
			awaitActivityTask(app, session, func(task protocol.Task) bool { return task.State == "done" })

			serverActivityTurn(t, w, app, view, server, session, "second turn after resume", "Fixed the tax calculation.")
			task := w.HeadlessTask()
			if !strings.Contains(task.Prompt, "Fixed the tax calculation.") || strings.Contains(task.Prompt, "old work from yesterday") {
				t.Errorf("resumed session activity prompt = %q, want only post-reseed output without pre-resume history", task.Prompt)
			}
			task.Answer("Fixed tax calculation")
			awaitActivity(app, session, "Fixed tax calculation")
		})
	})
}

func TestAnAppServerSessionsActivityLineCatchesUpWithARunThatEndedWhileTheUserWasAway(t *testing.T) {
	eachAppServer(t, func(t *testing.T, h fakeagent.Harness) {
		w := newTitlingWorld(t, h, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		setSetting(t, app, "activity.enabled", "true")
		setSetting(t, app, "activity.config", `{"agent":"claude"}`)
		present := func(atComputer bool) {
			app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0), ScreenLocked: protocol.Ptr(!atComputer)})
			listTasks(app)
		}
		_, _, server := appServerSession(t, w, app, h, func(m *protocol.SpawnSessionMessage) {
			m.Label = protocol.Ptr("seed-server")
		})
		server.StartedElsewhere("earlier-catchup", w.Path("shop"), "earlier work")
		resume := protocol.SpawnSessionMessage{
			Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(uuid.NewString()), Agent: string(h),
			Cwd: w.Path("shop"), Label: protocol.Ptr("checkout"), ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
			ResumeSessionID: protocol.Ptr("earlier-catchup"),
		}
		app.Send(resume)
		resumed := testworld.Await(app, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return r.ID == resume.ID })
		if !resumed.Success {
			t.Fatalf("resume earlier-catchup: %s", protocol.Deref(resumed.Error))
		}
		session := string(resumed.ID)
		view := w.Launched(session)
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		present(true)
		serverActivityTurn(t, w, app, view, server, session, "read the plan", "I read the plan.")
		awaitActivityTask(app, session, func(task protocol.Task) bool { return task.State == "done" })
		w.awaitJobsSettled()

		present(false)
		presenceTierIs(t, cli, "while the run ends", "away")
		serverActivityTurn(t, w, app, view, server, session, "fix the cart test", "The cart test is fixed.")

		present(true)
		w.advance(time.Minute)
		task := w.HeadlessTask()
		if !strings.Contains(task.Prompt, "The cart test is fixed.") || strings.Contains(task.Prompt, "I read the plan.") {
			t.Errorf("the activity prompt %q, want only the run that ended while the user was away", task.Prompt)
		}
		task.Answer("Fixed the cart test")
		awaitActivity(app, session, "Fixed the cart test")
	})
}

func serverActivityTurn(t *testing.T, w *world, app *testworld.Peer, view *fakeagent.Run, server *fakeagent.AppServer, session, prompt, reply string) {
	t.Helper()
	mark := len(app.Log())
	app.TypeLine(session, prompt)
	view.Prompted()
	server.Prompted(view.ConversationID)
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	replied := time.Now()
	server.Reply(view.ConversationID, reply+" <!-- attn:state=idle -->")
	answerTurnVerdict(t, w, "DONE")
	awaitIdleSince(t, app, session, replied)
}

func TestTurningActivityOffClearsEveryLineAndKeepsARunningOneFromLanding(t *testing.T) {
	w, app, cli, session, agent := watchedActivityWorld(t)
	activityTurn(t, w, app, agent, session, "run the frontend tests", "The frontend suite is running.")
	w.HeadlessTask().Answer("Running the frontend test suite")
	awaitActivity(app, session, "Running the frontend test suite")

	activityTurn(t, w, app, agent, session, "update the changelog", "Updated the changelog.")
	task := w.HeadlessTask()
	setSetting(t, app, "activity.enabled", "false")
	if line := protocol.Deref(activitySession(t, cli, session).Activity); line != "" {
		t.Errorf("after turning activity off the line is %q", line)
	}
	task.Answer("Updating the changelog")
	awaitActivityTask(app, session, func(task protocol.Task) bool { return task.State == "done" })
	if line := protocol.Deref(activitySession(t, cli, session).Activity); line != "" {
		t.Errorf("a line generated while the feature was turned off landed: %q", line)
	}
}

func TestALineAboutAClearedConversationNeverLandsOnTheSessionAfterIt(t *testing.T) {
	w, app, cli, session, agent := watchedActivityWorld(t)
	activityTurn(t, w, app, agent, session, "run the frontend tests", "The frontend suite is running.")
	w.HeadlessTask().Answer("Running the frontend test suite")
	awaitActivity(app, session, "Running the frontend test suite")

	activityTurn(t, w, app, agent, session, "publish the notes", "Published the release notes.")
	task := w.HeadlessTask()
	next := clearClaude(app, agent, session)
	if line := protocol.Deref(activitySession(t, cli, string(next.ID)).Activity); line != "" {
		t.Errorf("the session /clear opened shows the old conversation's line %q", line)
	}
	task.Answer("Publishing the release notes")
	awaitActivityTask(app, session, func(task protocol.Task) bool { return task.State == "done" })
	if line := protocol.Deref(activitySession(t, cli, string(next.ID)).Activity); line != "" {
		t.Errorf("a line about the cleared conversation landed on the session after it: %q", line)
	}
}

func watchedActivityWorld(t *testing.T) (*world, *testworld.Peer, *client.Client, string, *fakeagent.Run) {
	t.Helper()
	w := newTitlingWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "activity.enabled", "true")
	setSetting(t, app, "activity.config", `{"agent":"claude"}`)
	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
	session, agent := spawnActivitySession(w, app)
	return w, app, cli, session, agent
}

func spawnActivitySession(w *world, app *testworld.Peer) (string, *fakeagent.Run) {
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("checkout")
	})
	return session, w.Launched(session)
}

func activityTurn(t *testing.T, w *world, app *testworld.Peer, agent *fakeagent.Run, session, prompt, reply string) {
	t.Helper()
	app.TypeLine(session, prompt)
	if got := agent.Prompted(); got != prompt {
		t.Fatalf("claude received %q, want %q", got, prompt)
	}
	replied := time.Now()
	agent.Reply(reply + " <!-- attn:state=idle -->")
	answerTurnVerdict(t, w, "DONE")
	awaitIdleSince(t, app, session, replied)
}

func activityStatus(t *testing.T, cli *client.Client) *protocol.ActivityStatusResult {
	t.Helper()
	status, err := cli.ActivityStatus()
	if err != nil {
		t.Fatal(err)
	}
	return status
}

func activitySession(t *testing.T, cli *client.Client, session string) protocol.ActivityStatusSession {
	t.Helper()
	for _, s := range activityStatus(t, cli).Sessions {
		if string(s.ID) == session {
			return s
		}
	}
	t.Fatalf("activity status lists no session %s", session)
	return protocol.ActivityStatusSession{}
}

func awaitActivity(app *testworld.Peer, session, line string) {
	app.T.Helper()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.Activity) == line })
}

func activityTask(app *testworld.Peer, session string) (protocol.Task, bool) {
	app.T.Helper()
	requestID := uuid.NewString()
	listed := testworld.Request(app, protocol.TaskListMessage{Cmd: protocol.CmdTaskList, RequestID: protocol.Ptr(requestID)},
		protocol.EventTaskListResult, func(r protocol.TaskListResultMessage) bool { return r.RequestID == requestID })
	for _, task := range listed.Tasks {
		if task.Kind == "session_activity" && task.Subject == session {
			return task, true
		}
	}
	return protocol.Task{}, false
}

func awaitActivityTask(app *testworld.Peer, session string, match func(protocol.Task) bool) {
	app.T.Helper()
	for {
		if task, ok := activityTask(app, session); ok && match(task) {
			return
		}
		testworld.Await[protocol.TasksChangedMessage](app, protocol.EventTasksChanged, nil)
	}
}

func awaitIdleSince(t *testing.T, app *testworld.Peer, session string, since time.Time) {
	t.Helper()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && !stateSince(t, s).Before(since)
	})
}
