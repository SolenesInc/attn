package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

const apiBeforeLaunch = 10

func (p *testPhone) sessionUntil(id string, done func(homegateway.HomeGatewaySession) bool) homegateway.HomeGatewaySession {
	p.t.Helper()
	for {
		for _, session := range p.sessions() {
			if session.ID == id && done(session) {
				return session
			}
		}
	}
}

func phoneLaunchShape(launch *homegateway.HomeGatewayLaunch) string {
	if launch == nil {
		return "none"
	}
	if launch.Error == nil {
		return launch.Step
	}
	return launch.Step + " (" + *launch.Error + ")"
}

func TestAPhoneSeesTheStepALaunchRunsSinceAPI11(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := launchTilesOn(t, w)
	setSetting(t, app, "phone_access_enabled", "true")
	current := connectPhone(t, w, "phone-current", app.SelectedProfile())
	current.welcomed()
	old := connectPhone(t, w, "phone-old", app.SelectedProfile())
	old.hello(apiBeforeLaunch)
	var welcome homegateway.HomeGatewayWelcome
	old.next("welcome", &welcome)

	held := w.PauseAt(pausepoint.LaunchStepRunning)
	id := sendSpawn(t, app, fakeagent.Claude, w.Path("shop"))
	held.Await()

	launching := current.sessionUntil(id, func(s homegateway.HomeGatewaySession) bool { return s.Launch != nil })
	if shape := phoneLaunchShape(launching.Launch); shape != "Check Claude Code" {
		t.Errorf("a phone of api %d sees launch %q while the harness step runs, want the step's label", homegateway.APIVersion, shape)
	}
	if launching.State != homegateway.HomeGatewaySessionStateLaunching {
		t.Errorf("the launching session is %s on the phone, want launching", launching.State)
	}
	if launching.TerminalID != nil {
		t.Errorf("the phone is offered terminal %s while the launch runs, want none until the terminal starts", *launching.TerminalID)
	}
	if seen := old.sessionUntil(id, func(homegateway.HomeGatewaySession) bool { return true }); seen.Launch != nil {
		t.Errorf("a phone of api %d sees launch %q, want no launch field below api 11", apiBeforeLaunch, phoneLaunchShape(seen.Launch))
	}

	held.Release()
	started := current.sessionUntil(id, func(s homegateway.HomeGatewaySession) bool { return s.Launch == nil })
	if started.TerminalID == nil || *started.TerminalID != app.Terminal(id) {
		t.Errorf("after the launch the phone is offered terminal %v, want the session's terminal %s", started.TerminalID, app.Terminal(id))
	}
	w.Launched(id)
}

func TestAPhoneSeesTheStepALaunchFailedAtWithItsError(t *testing.T) {
	w := newWorld(t, fakeagent.Plug)
	app := launchTilesOn(t, w)
	setSetting(t, app, "phone_access_enabled", "true")
	awaitHarnessOffered(app, "plug")
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()

	defer w.RefusePlugLaunches("plug could not start: the model provider is unreachable")()
	id := sendSpawn(t, app, fakeagent.Plug, w.Path("shop"))
	if result := awaitSpawnResult(app, id); result.Success {
		t.Fatalf("spawn_result = %+v, want the launch failure", result)
	}

	failed := phone.sessionUntil(id, func(s homegateway.HomeGatewaySession) bool { return s.Launch != nil && s.Launch.Error != nil })
	if !strings.HasPrefix(failed.Launch.Step, "Start ") || !strings.Contains(*failed.Launch.Error, "provider is unreachable") {
		t.Errorf("the phone sees launch %q, want the terminal step that failed with its error", phoneLaunchShape(failed.Launch))
	}
}
