package daemon_test

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func reloadPlug(app *testworld.Peer, session string) protocol.ReloadSessionResultMessage {
	app.T.Helper()
	return testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 100, Rows: 30},
		protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
}

func converse(t *testing.T, app *testworld.Peer, session string, run *fakeagent.Run, prompt string) {
	t.Helper()
	app.TypeLine(session, prompt)
	if got := run.Prompted(); got != prompt {
		t.Fatalf("plug for %s received %q, want %q", session, got, prompt)
	}
	working := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("Done. <!-- attn:state=idle -->")
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

func TestAReloadedPluginSessionResumesItsConversationOnTheLaunchItHad(t *testing.T) {
	w := newWorld(t, fakeagent.Plug)
	app := w.App()
	awaitHarnessOffered(app, "plug")
	session := w.Spawn(app, fakeagent.Plug, w.Path("shop"))
	first := w.Launched(session)

	if reloaded := reloadPlug(app, session); !reloaded.Success {
		t.Fatalf("reload: %s", protocol.Deref(reloaded.Error))
	}
	second := w.Launched(session)
	if !second.Resumed || second.ConversationID != first.ConversationID || slices.Contains(second.Argv, "--append-system-prompt") {
		t.Errorf("the reload ran plug resuming %v %s with guidance %v, want it resuming %s with no launch instructions its driver does not take",
			second.Resumed, second.ConversationID, slices.Contains(second.Argv, "--append-system-prompt"), first.ConversationID)
	}
	converse(t, app, session, second, "price the checkout")
}

func TestAReloadedDriverSessionResumesTheConversationItLastReportedWithoutAskingWhetherItIsAvailable(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"resume": true, "resume_availability": true, "state_reporting": true})
	awaitDriverAvailable(app, "snipe")
	session, run := spawnDriven(w, app, driver, w.Path("shop"))
	driver.mustReport("session.report_metadata", map[string]any{
		"session_id": run.SessionID, "run_id": run.RunID, "seq": 1,
		"metadata": map[string]string{"snipe_session_id": "native-id"}, "resume_session_id": "native-id",
	})

	reloaded := make(chan protocol.ReloadSessionResultMessage, 1)
	go func() { reloaded <- reloadPlug(app, session) }()
	select {
	case resumed := <-driver.launches:
		if resumed.Method != "driver.resume" || resumed.ResumeSessionID != "native-id" || string(resumed.Metadata) != `{"snipe_session_id":"native-id"}` {
			t.Errorf("the reload asked the driver %s for %q with metadata %s, want driver.resume of native-id with its metadata", resumed.Method, resumed.ResumeSessionID, resumed.Metadata)
		}
	case request := <-driver.requests:
		t.Fatalf("the reload asked the driver %s before resuming its live conversation", request.Method)
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("the reload never reached its driver")
	}
	if result := <-reloaded; !result.Success {
		t.Fatalf("reload: %s", protocol.Deref(result.Error))
	}
}

func TestAReloadedPluginSessionResumesWithItsPins(t *testing.T) {
	t.Setenv(fakeagent.PlugCapabilitiesEnv, "launch_instructions,model_pin,effort_pin,yolo")
	w := newWorld(t, fakeagent.Plug)
	app := w.App()
	awaitHarnessOffered(app, "plug")
	session := w.Spawn(app, fakeagent.Plug, w.Path("planner"), func(m *protocol.SpawnSessionMessage) {
		m.Model = protocol.Ptr("provider/model")
		m.Effort = protocol.Ptr("high")
		m.YoloMode = protocol.Ptr(true)
	})
	first := w.Launched(session)

	if reloaded := reloadPlug(app, session); !reloaded.Success {
		t.Fatalf("reload: %s", protocol.Deref(reloaded.Error))
	}
	second := w.Launched(session)
	model, _ := flagValue(second.Argv, "--model")
	effort, _ := flagValue(second.Argv, "--effort")
	if !second.Resumed || second.ConversationID != first.ConversationID || model != "provider/model" || effort != "high" || !second.Yolo {
		t.Errorf("the reload ran plug resuming %v %s on %q at %q (yolo %v), want it resuming %s on provider/model at high effort in yolo",
			second.Resumed, second.ConversationID, model, effort, second.Yolo, first.ConversationID)
	}
	converse(t, app, session, second, "plan the week")
}

func TestAPluginSessionKeepsRunningWhenItsDriverCannotRelaunchIt(t *testing.T) {
	t.Setenv(fakeagent.PlugCapabilitiesEnv, "launch_instructions")
	w := newWorld(t, fakeagent.Plug)
	app := w.App()
	awaitHarnessOffered(app, "plug")
	planner := w.Spawn(app, fakeagent.Plug, w.Path("planner"))
	worker := w.Spawn(app, fakeagent.Plug, w.Path("worker"))
	runs := map[string]*fakeagent.Run{planner: w.Launched(planner), worker: w.Launched(worker)}

	allow := w.RefusePlugLaunches("the plug session store is locked")
	if reloaded := reloadPlug(app, planner); reloaded.Success || !strings.Contains(protocol.Deref(reloaded.Error), "store is locked") {
		t.Errorf("reloading %s = %+v, want it failing with the driver's reason", planner, reloaded)
	}
	allow()

	for session, run := range runs {
		converse(t, app, session, run, "still there?")
	}
}

func TestReloadingASessionWhoseHarnessIsGoneIsRefusedNamingTheHarness(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	driver := connectDriver(t, w, "attn-house", "house", map[string]bool{"state_reporting": true})
	awaitDriverAvailable(app, "house")
	session, _ := spawnDriven(w, app, driver, w.Path("shop"))
	driver.leave(w)

	if reloaded := reloadPlug(app, session); reloaded.Success || !strings.Contains(protocol.Deref(reloaded.Error), `agent "house" is not available`) {
		t.Fatalf("reloading a session whose harness is gone = %+v, want it refused naming the harness", reloaded)
	}
	if got := queriedSession(t, w.Client(), session); got.Agent != "house" {
		t.Fatalf("the refused reload left the session as agent %q, want house", got.Agent)
	}
}

func TestAReloadedPluginSessionCarriesItsOpeningPromptUntilItStartsWorking(t *testing.T) {
	const prompt = "Investigate the retry queue"
	w := newWorld(t)
	app := w.App()
	driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{
		"initial_prompt":  true,
		"resume":          true,
		"state_reporting": true,
	})
	awaitDriverAvailable(app, "snipe")

	// First launch crashes before reporting a conversation or starting work.
	driver.mu.Lock()
	driver.argv = []string{"/bin/sh", "-c", "exit 1"}
	driver.mu.Unlock()
	session := w.Spawn(app, fakeagent.Harness("snipe"), w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr(prompt)
	})
	first := driver.launched()
	if first.Method != "driver.spawn" || first.InitialPrompt != prompt {
		t.Fatalf("first launch = %s prompt=%q, want driver.spawn with %q", first.Method, first.InitialPrompt, prompt)
	}
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool {
		return string(e.SessionID) == session
	})

	// Reload after the launch crash must still carry the opening prompt.
	driver.mu.Lock()
	driver.argv = []string{"/bin/cat"}
	driver.mu.Unlock()
	if reloaded := reloadPlug(app, session); !reloaded.Success {
		t.Fatalf("reload after crash: %s", protocol.Deref(reloaded.Error))
	}
	afterCrash := driver.launched()
	if afterCrash.Method != "driver.resume" || afterCrash.InitialPrompt != prompt {
		t.Fatalf("reload after crash asked %s with initial_prompt=%q, want driver.resume with %q", afterCrash.Method, afterCrash.InitialPrompt, prompt)
	}

	// Reporting idle before work begins must not drop the owed prompt on a live reload.
	if err := driver.state(afterCrash, 1, protocol.StateIdle); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if reloaded := reloadPlug(app, session); !reloaded.Success {
		t.Fatalf("live reload before working: %s", protocol.Deref(reloaded.Error))
	}
	whileBooting := driver.launched()
	if whileBooting.Method != "driver.resume" || whileBooting.InitialPrompt != prompt {
		t.Fatalf("live reload before working asked %s with initial_prompt=%q, want driver.resume with %q", whileBooting.Method, whileBooting.InitialPrompt, prompt)
	}

	// Once the plugin reports working, the opening prompt is taken and later reloads must not repeat it.
	driver.mustReport("session.report_metadata", map[string]any{
		"session_id": whileBooting.SessionID, "run_id": whileBooting.RunID, "seq": 1,
		"metadata": map[string]string{"snipe_session_id": "native-1"}, "resume_session_id": "native-1",
	})
	if err := driver.state(whileBooting, 2, protocol.StateWorking); err != nil {
		t.Fatal(err)
	}
	working := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if err := driver.state(whileBooting, 3, protocol.StateIdle); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	if reloaded := reloadPlug(app, session); !reloaded.Success {
		t.Fatalf("reload after working: %s", protocol.Deref(reloaded.Error))
	}
	afterWork := driver.launched()
	if afterWork.Method != "driver.resume" || afterWork.ResumeSessionID != "native-1" || afterWork.InitialPrompt != "" {
		t.Fatalf("reload after working asked %s for %q with initial_prompt=%q, want driver.resume of native-1 with empty initial_prompt",
			afterWork.Method, afterWork.ResumeSessionID, afterWork.InitialPrompt)
	}
}
