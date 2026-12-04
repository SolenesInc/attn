package main_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

var attnStackLeaves = []string{"a-discuss", "a-align", "a-plan", "a-prototype", "a-debug", "a-correct", "a-reframe", "a-sharpen", "a-reflect"}

func toolHome(t *testing.T, s *testworld.Stack) string {
	t.Helper()
	for _, v := range s.Vars {
		if home, ok := strings.CutPrefix(v, "ATTN_TOOL_HOME="); ok {
			return home
		}
	}
	t.Fatal("the stack has no ATTN_TOOL_HOME")
	return ""
}

func setOnHomeSeenByOutpost(t *testing.T, home *testworld.Stack, outpost *testworld.Peer, value string) {
	t.Helper()
	mark := outpost.EventCount()
	requireStdout(t, home.Attn("settings", "set", "attn_stack_enabled", value), value)
	testworld.AwaitSince(outpost, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return protocol.Deref(m.ChangedKey) == "attn_stack_enabled" && m.Settings["attn_stack_enabled"] == value
	})
}

func requireNoAttnStack(t *testing.T, skills, when string) {
	t.Helper()
	for _, root := range []string{".claude", ".agents"} {
		for _, leaf := range attnStackLeaves {
			if _, err := os.Stat(filepath.Join(skills, root, "skills", leaf)); !os.IsNotExist(err) {
				t.Errorf("%s, the outpost keeps %s/skills/%s: %v", when, root, leaf, err)
			}
		}
		if _, err := os.Stat(filepath.Join(skills, root, "skills", "attn-workflow", "SKILL.md")); err != nil {
			t.Errorf("%s, the outpost lost %s/skills/attn-workflow: %v", when, root, err)
		}
	}
}

func TestAnOutpostInstallsAndRemovesTheAttnStackWhenTheHomeChangesTheSetting(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	home.Start()
	outpost.Start()
	remote := outpost.App()
	pair.Connect()
	requireStdout(t, home.Attn("workflow", "install"))
	skills := toolHome(t, outpost)

	setOnHomeSeenByOutpost(t, home, remote, "true")
	for _, root := range []string{".claude", ".agents"} {
		for _, skill := range append([]string{"attn-workflow"}, attnStackLeaves...) {
			if _, err := os.Stat(filepath.Join(skills, root, "skills", skill, "SKILL.md")); err != nil {
				t.Errorf("with the Attn Stack on at the home, the outpost lacks %s/skills/%s: %v", root, skill, err)
			}
		}
	}

	setOnHomeSeenByOutpost(t, home, remote, "false")
	requireNoAttnStack(t, skills, "with the Attn Stack off at the home")

	setOnHomeSeenByOutpost(t, home, remote, "true")
	mark := pair.App.EventCount()
	pair.Disconnect()
	testworld.AwaitSince(pair.App, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateLost
	})
	requireStdout(t, outpost.Attn("enrollment", "leave"), "no longer enrolled")
	requireNoAttnStack(t, skills, "after it leaves a home with the Attn Stack on")
}
