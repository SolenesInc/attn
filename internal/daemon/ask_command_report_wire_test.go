package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASignInsFirstScreenReachesTheAgentOnlyFromABlockThatAsksForItsLastLines(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr("sign in") })
	w.Launched(asker).Prompted()
	signIns := []string{"gh", "npm", "docker"}
	var markdown strings.Builder
	markdown.WriteString("Sign in.\n\n")
	for _, name := range signIns {
		screen, err := os.ReadFile(filepath.Join("testdata", "ask-sign-in", name+".txt"))
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(w.Path("shop"), name+".txt"), screen, 0o644); err != nil {
			t.Fatal(err)
		}
		for _, words := range []string{"", " report=tail"} {
			fmt.Fprintf(&markdown, "~~~sh home:%s shell=bash%s\ncat %s.txt\n~~~\n\n", w.Path("shop"), words, name)
		}
	}
	markdown.WriteString(":::question\nSigned in?\n- [ ] Yes\n- [ ] No\n:::\n")
	asked, err := cli.AskOpen(protocol.SessionID(asker), "", markdown.String(), "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	for block := 1; block <= 2*len(signIns); block++ {
		result, _, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			m.Cwd = ""
			m.Placement = &protocol.SessionPlacement{AskID: protocol.Ptr(asked.ID), AskCommand: protocol.Ptr(block)}
		})
		if !result.Success {
			t.Fatalf("opening block %d: %s", block, protocol.Deref(result.Error))
		}
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			return slices.ContainsFunc(m.Asks, func(a protocol.Ask) bool {
				return a.ID == asked.ID && len(a.Commands) >= block && len(a.Commands[block-1].Runs) == 1 && a.Commands[block-1].Runs[0].State == protocol.AskCommandRunStateEnded
			})
		})
	}

	told := map[int]string{}
	for _, item := range readInbox(t, cli, asker, 50).Items {
		var block int
		if _, err := fmt.Sscanf(item.Content[strings.Index(item.Content, "block "):], "block %d of your ask", &block); err == nil {
			told[block] = item.Content
		}
	}
	for i, name := range signIns {
		screen, _ := os.ReadFile(filepath.Join("testdata", "ask-sign-in", name+".txt"))
		lines := strings.Split(strings.TrimRight(string(screen), "\n"), "\n")
		status, tail := told[2*i+1], told[2*i+2]
		t.Logf("%s, default:\n%s\n%s, report=tail:\n%s", name, status, name, tail)
		for _, line := range lines {
			if line = strings.TrimSpace(line); line == "" {
				continue
			}
			if strings.Contains(status, line) {
				t.Errorf("the %s block without report=tail told the agent %q, which it printed; want only its exit status and duration", name, line)
			}
			if !strings.Contains(tail, line) {
				t.Errorf("the %s block with report=tail told the agent %q; want its printed line %q", name, tail, line)
			}
		}
		if strings.Contains(tail, "[REDACTED]") {
			t.Errorf("the %s screen holds no secret, yet the agent read %q", name, tail)
		}
	}
}
