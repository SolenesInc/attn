package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

type pluginAgentTools struct {
	URL         string `json:"url"`
	Credential  string `json:"credential"`
	Name        string `json:"name"`
	Description string `json:"description"`
}

func launchAgentTools(t *testing.T, launch driverLaunch) *pluginAgentTools {
	t.Helper()
	return launch.AgentTools
}

func TestAPluginHarnessThatAsksForAgentToolsLaunchesWithItsTerminalsEndpoint(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	seed := plantForTools(t, w)
	asking := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"agent_tools": true, "resume": true})
	plain := connectDriver(t, w, "plain-plugin", "plain", map[string]bool{"resume": true})
	awaitDriverAvailable(app, "snipe")
	awaitDriverAvailable(app, "plain")

	_, unasked := spawnDriven(w, app, plain, w.Path("shop"))
	if tools := launchAgentTools(t, unasked); tools != nil {
		t.Errorf("a driver that did not declare agent_tools was given %+v, want none", tools)
	}
	session, spawned := spawnDriven(w, app, asking, w.Path("shop"))
	tools := launchAgentTools(t, spawned)
	if tools == nil || tools.URL != "http://"+w.WSAddr+"/mcp" || tools.Credential == "" || tools.Name != "" || tools.Description == "" || strings.Contains(tools.Description, "\n") {
		t.Fatalf("driver.spawn carried agent_tools %+v, want this daemon's /mcp, a credential and a one-line description", tools)
	}
	agent := agentToolsCaller{w: w, bearer: tools.Credential}
	agent.mustCall(t, "seed_note", map[string]any{"seed": seed, "text": "From the plugin harness."})
	if author, _ := newestNoteAuthor(t, w, seed); author != session {
		t.Errorf("the plugin harness's note is by %s, want %s, its session", author, session)
	}

	if reloaded := reloadPlug(app, session); !reloaded.Success {
		t.Fatalf("reload: %s", protocol.Deref(reloaded.Error))
	}
	resumed := asking.launched()
	if again := launchAgentTools(t, resumed); resumed.Method != "driver.resume" || again == nil || *again != *tools {
		t.Errorf("%s carried agent_tools %+v, want the terminal's endpoint %+v again", resumed.Method, again, *tools)
	}
}
