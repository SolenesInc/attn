package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestALaunchCutShortByADaemonCrashResumesAfterTheRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.StartCrashingAt("launch-step-running-crash")
	app := s.App()
	setSetting(t, app, "launch_tile_enabled", "true")
	id := sendSpawn(t, app, fakeagent.Claude, s.Path("shop"))
	s.AwaitCrash()

	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, id, func(x protocol.Session) bool { return x.Launch == nil })
	s.Launched(id)
	if !app.Placed(id) {
		t.Errorf("the resumed launch's session has no pane")
	}
}
