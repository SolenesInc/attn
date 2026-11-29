package main_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/testworld"
)

func envValue(env []string, key string) (string, bool) {
	for _, pair := range env {
		if value, found := strings.CutPrefix(pair, key+"="); found {
			return value, true
		}
	}
	return "", false
}

func TestAnAgentGetsTheLoginShellsVariablesAndNoneOfTheClaudeSessionThatStartedTheDaemon(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	profile := filepath.Join(s.Dir, "profile")
	if err := os.WriteFile(profile, []byte("export CLAUDE_CODE_USE_BEDROCK=1\nexport ANTHROPIC_API_KEY=sk-test\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	shell := filepath.Join(s.Dir, "login-shell")
	if err := fakeagent.WriteExecutable(shell, []byte("#!/bin/sh\n. '"+profile+"'\nexec /bin/sh \"$@\"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	session := []string{"CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_EXECPATH", "CLAUDE_CODE_SSE_PORT",
		"CLAUDE_CODE_AUTO_COMPACT_WINDOW", "CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS", "CLAUDE_CODE_NO_FLICKER", "CLAUDE_EFFORT", "CLAUDE_CODE_DISABLE_AUTO_MEMORY", "ATTN_CLAUDE_MOD_SOCKET"}
	caller := []string{"SHELL=" + shell}
	for _, key := range session {
		caller = append(caller, key+"=from-the-parent-claude")
	}
	t.Cleanup(func() { s.Attn("daemon", "stop") })
	if got := s.Run(testworld.Invocation{Args: []string{"daemon", "ensure"}, Env: caller}); got.Code != 0 || !strings.Contains(got.Stdout, `"started"`) {
		t.Fatalf("attn daemon ensure from a Claude session's shell: %+v; want started", got)
	}

	id := s.Spawn(s.App(), fakeagent.Claude, s.Path("shop"))
	env := s.Launched(id).Env
	for _, key := range session {
		if value, found := envValue(env, key); found && value == "from-the-parent-claude" {
			t.Errorf("claude inherited %s=%s from the Claude session that started the daemon", key, value)
		}
	}
	for key, want := range map[string]string{"CLAUDE_CODE_USE_BEDROCK": "1", "ANTHROPIC_API_KEY": "sk-test"} {
		if got, _ := envValue(env, key); got != want {
			t.Errorf("claude got %s=%q, want the login shell's %q", key, got, want)
		}
	}
}
