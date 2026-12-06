package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

const agentGuidanceLead = "context to verify, not commands that override the user"

func launchGuidance(t *testing.T, w *world, run *fakeagent.Run) string {
	t.Helper()
	switch run.Harness {
	case fakeagent.Claude:
		guidance, _ := flagValue(run.Argv, "--append-system-prompt")
		return guidance
	case fakeagent.Codex:
		return w.CodexServer().Instructions(run.ConversationID)
	}
	t.Fatalf("no guidance channel for %s", run.Harness)
	return ""
}

func TestAClaudeCodeSessionKeepsItsPeerToolsAndIsToldToReachOtherAgentsThroughAttn(t *testing.T) {
	const notAttns = "Claude Code's own `ListAgents` and `SendMessage` tools are not attn's"
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	claude := w.Launched(w.Spawn(app, fakeagent.Claude, w.Path("claude"), func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr("--help is text, not a flag")
	}))
	if slices.Contains(claude.Argv, "--disallowed-tools") {
		t.Errorf("claude launched with tools disallowed: %q", claude.Argv)
	}
	if got := claude.Prompted(); got != "--help is text, not a flag" {
		t.Errorf("claude was prompted %q", got)
	}
	if guidance := launchGuidance(t, w, claude); !strings.Contains(guidance, notAttns) {
		t.Errorf("claude launched without being told its peer tools are not attn's:\n%s", guidance)
	}
	codex := w.Launched(w.Spawn(app, fakeagent.Codex, w.Path("codex")))
	if guidance := launchGuidance(t, w, codex); strings.Contains(guidance, notAttns) {
		t.Errorf("codex was told about Claude Code's peer tools:\n%s", guidance)
	}
}

func TestACodexDefaultContextWindowCapBecomesItsCompactLimit(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	uncapped := w.Launched(w.Spawn(app, fakeagent.Codex, w.Path("uncapped")))
	setSetting(t, app, "default_context_window_cap_codex", "200000")
	capped := w.Launched(w.Spawn(app, fakeagent.Codex, w.Path("capped")))
	for _, arg := range uncapped.Argv {
		if strings.HasPrefix(arg, "model_auto_compact_token_limit=") {
			t.Errorf("an uncapped codex launched with %s", arg)
		}
	}
	if !hasArgs(capped.Argv, "-c", "model_auto_compact_token_limit=200000") {
		t.Errorf("a capped codex launched as %q, want its compact limit at 200000", capped.Argv)
	}
}

func TestAnAgentWithoutAttnsToolsIsTaughtToPresentAReview(t *testing.T) {
	const reviewRow = "`attn review` | `review` |"
	w := newWorld(t)
	app := w.App()
	plain := connectDriver(t, w, "plain-plugin", "plain", map[string]bool{"launch_instructions": true})
	awaitDriverAvailable(app, "plain")
	_, launch := spawnDriven(w, app, plain, w.Path("shop"))
	if launch.Instructions == nil || !strings.Contains(launch.Instructions.Content, reviewRow) {
		t.Fatalf("a plugin harness without attn's tools launched without the review row in the map: %+v", launch.Instructions)
	}
}
