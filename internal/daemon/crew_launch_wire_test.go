package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestCrewReachesSharedCodexWithoutHarnessMemory(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Codex)
	cli, app := w.Client(), w.App()
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("codex")})
	day := startCrew(t, cli, "keel", "")
	t.Cleanup(func() {
		if t.Failed() {
			if peek, err := cli.AgentPeek(string(day.SessionID)); err == nil && peek.Screen != nil {
				t.Log(peek.Screen.Text)
			}
		}
	})
	run := w.Launched(string(day.SessionID))
	if got, want := run.Prompted(), prompts.RenderText("crew", "new-session", nil); got != want {
		t.Fatalf("wake prompt = %q, want %q", got, want)
	}
	testworld.AwaitSession(app, string(day.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	config := w.CodexServer().MemoryConfig(run.ConversationID)
	if config["features.memories"] != false || config["memories.generate_memories"] != false {
		t.Fatalf("shared Codex memory config = %v", config)
	}
	if instructions := w.CodexServer().Instructions(run.ConversationID); !strings.Contains(instructions, "## How you work") {
		t.Fatalf("shared Codex missed the crew priming: %s", instructions)
	}
}

func TestCrewDisablesClaudeMemoryAtLaunch(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	woken := startCrew(t, cli, "trellis", "")
	run := w.Launched(string(woken.SessionID))
	if got, want := run.Prompted(), prompts.RenderText("crew", "new-session", nil); got != want {
		t.Fatalf("wake prompt = %q, want %q", got, want)
	}
	if !strings.Contains(strings.Join(run.Argv, "\n"), "## How you work") {
		t.Fatalf("Claude missed the operating model")
	}
	if !slices.Contains(run.Env, "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1") {
		t.Fatalf("Claude launched with memory on: %q", run.Env)
	}
	agent := w.Spawn(app, fakeagent.Claude, w.Path("work"))
	if slices.Contains(w.Launched(agent).Env, "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1") {
		t.Fatal("an ordinary agent launched with memory off")
	}
}

func TestCrewSuccessorGetsTheOperatingModelAndDiscoveryPrompt(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude, fakeagent.Codex)
	cli := w.Client()
	day := startCrew(t, cli, "trellis", "")
	w.Launched(string(day.SessionID)).Prompted()
	switchCrewHarness(t, cli, "trellis", "codex")
	handed := crewHandoff(t, cli, string(day.SessionID), "Follow s-example to the current work.", false)
	next := w.Launched(string(protocol.Deref(handed.SessionID)))
	if got, want := next.Prompted(), prompts.RenderText("crew", "successor", nil); got != want {
		t.Fatalf("successor prompt = %q, want %q", got, want)
	}
	for _, want := range []string{"## How you work", "Follow s-example to the current work."} {
		if instructions := w.CodexServer().Instructions(next.ConversationID); !strings.Contains(instructions, want) {
			t.Fatalf("successor launch missed %q", want)
		}
	}
}

func TestACrewMemberRunsOnSigmaWithTheOperatingModelAsItsInstructions(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "sigma_enabled", "true")
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("sigma")})
	day := string(startCrew(t, cli, "keel", "").SessionID)
	server := w.AppServer(fakeagent.Sigma)
	if got, want := server.Prompted(day).Text, prompts.RenderText("crew", "new-session", nil); got != want {
		t.Fatalf("wake prompt = %q, want %q", got, want)
	}
	if instructions := server.Started(day).Instructions; !strings.Contains(instructions, "## How you work") {
		t.Fatalf("the Sigma member's conversation started without the crew priming as its instructions: %q", instructions)
	}
}

func TestASecondStartOfASigmaCrewMemberFindsItsRunningChat(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "sigma_enabled", "true")
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("sigma")})
	day := startCrew(t, cli, "keel", "").SessionID
	w.AppServer(fakeagent.Sigma).Prompted(string(day))
	if again := startCrew(t, cli, "keel", ""); !again.AlreadyInSession || again.SessionID != day {
		t.Fatalf("starting keel while its chat runs = %+v, want it already in session %s", again, day)
	}
}
