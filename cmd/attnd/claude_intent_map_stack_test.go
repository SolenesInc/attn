//go:build realclaude

package main_test

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestARealClaudesSubagentWithOneToolStartsWithTheWholeMapAndItsForkWithNoSecondCopy(t *testing.T) {
	settings, maps := intentMaps(t)
	wholeMap := maps[strings.Join(settings, ",")]
	for _, tc := range []struct {
		name string
		kind func(*protocol.SpawnSessionMessage)
	}{
		{"terminal", func(*protocol.SpawnSessionMessage) {}},
		{"chat", inChat},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			_, model, s, work, configDir := realClaudeOnAFakeModel(t)
			if err := os.MkdirAll(filepath.Join(configDir, "agents"), 0o700); err != nil {
				t.Fatal(err)
			}
			for file, contents := range map[string]string{
				"settings.json":            `{"permissions":{"defaultMode":"acceptEdits","allow":["Agent"]}}`,
				"agents/release-reader.md": "---\nname: release-reader\ndescription: reads a release\ntools: mcp__attn__attn_record\n---\nRead one release.\n",
			} {
				if err := os.WriteFile(filepath.Join(configDir, file), []byte(contents), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			s.Vars = append(s.Vars, "CLAUDE_CODE_FORK_SUBAGENT=1")
			start := func(after, agentType, prompt string) fakeclaudeapi.Rule {
				input, err := json.Marshal(map[string]string{"description": "Check the release", "subagent_type": agentType, "prompt": prompt})
				if err != nil {
					t.Fatal(err)
				}
				return fakeclaudeapi.Rule{When: fakeclaudeapi.When{Prompt: after}, Times: 1, Reply: fakeclaudeapi.Reply{ToolUse: []fakeclaudeapi.ToolUse{{Name: "Agent", Input: input}}}}
			}
			const brief, readerPrompt, forkPrompt = "check the release", "read the release notes", "compare the release tags"
			model.Script([]fakeclaudeapi.Rule{start(brief, "release-reader", readerPrompt), start("Noted.", "fork", forkPrompt)})
			s.Start()
			for key, value := range map[string]string{"chat_agents_enabled": "true", "auto_approve_enabled": "false"} {
				requireStdout(t, s.Attn("settings", "set", key, value), value)
			}
			for _, key := range settings {
				requireStdout(t, s.Attn("settings", "set", key, "true"), "true")
			}

			app := s.App()
			s.Spawn(app, fakeagent.Claude, work, tc.kind, func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr(brief) })
			if tc.name == "terminal" {
				s.AwaitTimer(claudemod.PollHoldTimer)
			}
			requested := func(prompt string) string {
				model.AwaitPrompt(t, prompt)
				seen := model.Prompts()
				return seen[slices.IndexFunc(seen, func(p string) bool { return strings.Contains(p, prompt) })]
			}
			if offered := model.AwaitToolsOffered(t, readerPrompt); slices.Contains(offered, "mcp__attn__skill") || !slices.Contains(offered, "mcp__attn__attn_record") {
				t.Fatalf("the reader was offered %q, want attn_record alone of attn's tools", offered)
			}
			if first := requested(readerPrompt); strings.Count(first, wholeMap) != 1 {
				t.Errorf("the reader's first request holds the map %d times, want once: %q", strings.Count(first, wholeMap), first)
			}
			if first := requested(forkPrompt); strings.Contains(first, "SubagentStart") {
				t.Errorf("the fork, which starts with its parent's system prompt, got the map again: %q", first)
			}
		})
	}
}

func TestARealClaudeResumedInATerminalReadsTheMapItWasLaunchedWithAndNotAnEarlierOne(t *testing.T) {
	t.Parallel()
	settings, maps := intentMaps(t)
	claude, model, s, work, _ := realClaudeOnAFakeModel(t)
	const conversation = "5b0c7b53-52a4-4a51-8f39-1d0f4c1f7a11"
	outside := exec.CommandContext(t.Context(), claude, "-p", "started outside attn", "--session-id", conversation)
	outside.Dir, outside.Env = work, append(os.Environ(), s.Vars...)
	if out, err := outside.CombinedOutput(); err != nil {
		t.Fatalf("claude -p outside attn: %v: %s", err, out)
	}
	s.Start()
	for _, key := range settings {
		requireStdout(t, s.Attn("settings", "set", key, "true"), "true")
	}
	requireMap := func(prompt, want string) {
		t.Helper()
		system := model.AwaitSystemPrompt(t, prompt)
		if strings.Count(system, want) != 1 {
			t.Errorf("asked %q, Claude's system prompt holds the map %d times, want once: %q", prompt, strings.Count(system, want), system)
		}
	}

	app := s.App()
	id := s.Spawn(app, fakeagent.Claude, work, func(m *protocol.SpawnSessionMessage) {
		m.ResumeSessionID, m.InitialPrompt = protocol.Ptr(conversation), protocol.Ptr("carry on in attn")
	})
	s.AwaitTimer(claudemod.PollHoldTimer)
	requireMap("carry on in attn", maps[strings.Join(settings, ",")])

	requireStdout(t, s.Attn("settings", "set", settings[0], "false"), "false")
	if r := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(id), Cols: 100, Rows: 30}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == id }); !r.Success {
		t.Fatalf("reload: %+v", r)
	}
	s.AwaitTimer(claudemod.PollHoldTimer)
	app.TypeLine(id, "carry on after the reload")
	requireMap("carry on after the reload", maps[strings.Join(settings[1:], ",")])
}

func realClaudeOnAFakeModel(t *testing.T) (claude string, model *fakeclaudeapi.Model, s *testworld.Stack, work, configDir string) {
	t.Helper()
	claude, err := exec.LookPath("claude")
	if err != nil {
		t.Skip("claude is not on PATH")
	}
	model = fakeclaudeapi.Start(t)
	s = testworld.NewStack(t, testworld.WithRealClaude(claude))
	work, configDir = s.Path("shop"), filepath.Join(s.Dir, "toolhome", ".claude")
	writeClaudeConfig(t, claude, configDir, work)
	s.Vars = append(s.Vars,
		"CLAUDE_CONFIG_DIR="+configDir,
		"ANTHROPIC_BASE_URL="+model.URL,
		"ANTHROPIC_API_KEY="+fakeclaudeapi.APIKey,
		"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
		"DISABLE_AUTOUPDATER=1",
	)
	return claude, model, s, work, configDir
}

// intentMaps returns the settings the map depends on and the generated map for each comma-joined set of those that are on.
func intentMaps(t *testing.T) (settings []string, maps map[string]string) {
	t.Helper()
	raw, err := os.ReadFile("../../internal/daemon/agent_tools_generated.json")
	if err != nil {
		t.Fatal(err)
	}
	var catalog struct {
		Settings     []string          `json:"instruction_settings"`
		Instructions map[string]string `json:"instructions"`
	}
	if err := json.Unmarshal(raw, &catalog); err != nil {
		t.Fatal(err)
	}
	return catalog.Settings, catalog.Instructions
}
