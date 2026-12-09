package daemon_test

import (
	"net"
	"os"
	"os/exec"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const chromiumEnv = "ATTN_TEST_CHROMIUM"

func TestAHostileArtifactInChromiumReachesNothingPastItsGuards(t *testing.T) {
	if os.Getenv(chromiumEnv) == "" {
		t.Skip(chromiumEnv + " is unset: CI's Daemon (1) job sets it after installing testdata/artifact-browser and its Chromium")
	}
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "artifacts_enabled", "true")
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	_, port, err := net.SplitHostPort(w.WSAddr)
	if err != nil {
		t.Fatal(err)
	}
	a := artifactWorld{t: t, w: w, port: port}
	agent := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	run := w.Launched(agent)
	awaitClaudeAtItsPrompt(app, agent)
	hostile, err := os.ReadFile("testdata/artifact-browser/hostile.html")
	if err != nil {
		t.Fatal(err)
	}
	published, err := a.publish(agent, "hostile.html", string(hostile), nil)
	if err != nil {
		t.Fatal(err)
	}

	const words = "make the heading smaller"
	browser := exec.Command("node", "testdata/artifact-browser/guards.mjs", "http://"+pageOf(published.Artifact.ID)+":"+port+"/", words)
	out, err := browser.CombinedOutput()
	if err != nil {
		t.Fatalf("the browser check failed (%v):\n%s", err, out)
	}
	t.Logf("the browser check:\n%s", out)

	if got := run.Prompted(); !strings.HasPrefix(got, "The user commented on artifact hostile (version 1), seen in a ") || !strings.HasSuffix(got, "): "+words) || strings.Count(got, "\n1. ") != 1 || strings.Contains(got, "forged") {
		t.Fatalf("the agent's first message is\n%s\nwant only the comment typed in attn's box", got)
	}
	run.Reply("Noted. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, agent, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if result := commentFromApp(app, published.Artifact.ID, launcherComments[:1]); !result.Success {
		t.Fatalf("a comment from the app answered %s, want it sent", protocol.Deref(result.Error))
	}
	if got := run.Prompted(); !strings.HasPrefix(got, "The user commented on artifact hostile (version 1), seen in a 1100×813 window:") || !strings.HasSuffix(got, launcherComments[0].Words) {
		t.Fatalf("the agent's next message is\n%s\nwant the app's comment, with nothing from the artifact before it", got)
	}
}
