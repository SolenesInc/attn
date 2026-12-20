package main_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

var attnStackLeaves = []string{"a-discuss", "a-align", "a-plan", "a-prototype", "a-debug", "a-correct", "a-reframe", "a-sharpen", "a-reflect", "a-catchup", "a-catchup-video"}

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

func setOnHomeSeenByOutpost(t *testing.T, home *testworld.Stack, outpost *testworld.Peer, key, value string) {
	t.Helper()
	mark := outpost.EventCount()
	requireStdout(t, home.Attn("settings", "set", key, value), value)
	testworld.AwaitSince(outpost, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return protocol.Deref(m.ChangedKey) == key && m.Settings[key] == value
	})
}

func awaitOutpostAppliedEverythingQueued(t *testing.T, home *testworld.Stack, outpost *testworld.Peer) {
	t.Helper()
	setOnHomeSeenByOutpost(t, home, outpost, "theme", "light")
	setOnHomeSeenByOutpost(t, home, outpost, "theme", "dark")
}

func requireAttnStack(t *testing.T, skills, when string) {
	t.Helper()
	for _, root := range []string{".claude", ".agents"} {
		for _, skill := range append([]string{"attn-workflow"}, attnStackLeaves...) {
			if _, err := os.Stat(filepath.Join(skills, root, "skills", skill, "SKILL.md")); err != nil {
				t.Errorf("%s, the outpost lacks %s/skills/%s: %v", when, root, skill, err)
			}
		}
	}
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

func restartOutpostWithoutAttnStackLeaves(t *testing.T, pair *testworld.OutpostPair, skills string) *testworld.Peer {
	t.Helper()
	mark := pair.App.EventCount()
	pair.Disconnect()
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachUnreachable)
	pair.Outpost.Stop()
	for _, root := range []string{".claude", ".agents"} {
		for _, leaf := range attnStackLeaves {
			if err := os.RemoveAll(filepath.Join(skills, root, "skills", leaf)); err != nil {
				t.Fatal(err)
			}
		}
	}
	pair.Outpost.Start()
	mark = pair.App.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	defer stopRetries()
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachReachable)
	return pair.Outpost.App()
}

func TestAnOutpostFollowsTheAttnStackSettingOfItsHome(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	home.Start()
	outpost.Start()
	remote := outpost.App()
	pair.Connect()
	requireStdout(t, home.Attn("workflow", "install"))
	skills := toolHome(t, outpost)

	setOnHomeSeenByOutpost(t, home, remote, "attn_stack_enabled", "true")
	requireAttnStack(t, skills, "with the Attn Stack on at the home")

	remote = restartOutpostWithoutAttnStackLeaves(t, pair, skills)
	awaitOutpostAppliedEverythingQueued(t, home, remote)
	requireAttnStack(t, skills, "after an outpost without the leaves restarts while the Attn Stack is on at the home")

	setOnHomeSeenByOutpost(t, home, remote, "attn_stack_enabled", "false")
	requireNoAttnStack(t, skills, "with the Attn Stack off at the home")

	setOnHomeSeenByOutpost(t, home, remote, "attn_stack_enabled", "true")
	stuck := filepath.Join(skills, ".claude", "skills", "a-discuss")
	if err := os.Chmod(stuck, 0o555); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(stuck, 0o755) })
	setOnHomeSeenByOutpost(t, home, remote, "attn_stack_enabled", "false")
	if _, err := os.Stat(filepath.Join(stuck, "SKILL.md")); err != nil {
		t.Fatalf("the outpost removed %s from a folder it cannot write: %v", stuck, err)
	}
	if err := os.Chmod(stuck, 0o755); err != nil {
		t.Fatal(err)
	}
	requireStdout(t, home.Attn("settings", "set", "attn_stack_enabled", "false"), "false")
	awaitOutpostAppliedEverythingQueued(t, home, remote)
	requireNoAttnStack(t, skills, "after the home turns the Attn Stack off again once the outpost can reach the folder")

	setOnHomeSeenByOutpost(t, home, remote, "attn_stack_enabled", "true")
	mark := pair.App.EventCount()
	pair.Disconnect()
	testworld.AwaitSince(pair.App, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateLost
	})
	requireStdout(t, outpost.Attn("enrollment", "leave"), "no longer enrolled")
	requireNoAttnStack(t, skills, "after it leaves a home with the Attn Stack on")
}
