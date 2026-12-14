package main_test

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

func TestClosedCrewDaysKeepTheirTranscripts(t *testing.T) {
	t.Parallel()
	for _, agent := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(agent), func(t *testing.T) {
			s := testworld.NewStack(t, testworld.WithAgents(agent))
			writeCharter(t, s, "trellis")
			s.Vars = append(s.Vars, "ATTN_CONVERSATION_KEEP_GRACE_DAYS=0")
			s.Start()
			app := s.App()
			awaitAgentAvailable(app, agent)
			requireStdout(t, s.Attn("crew", "set", "trellis", "--agent", string(agent)), string(agent))
			var day protocol.CrewStartResult
			s.Attn("crew", "start", "trellis", "--json").JSON(t, &day)
			run := s.Launched(string(day.SessionID))
			run.Prompted()
			run.Reply("Ready for the day. <!-- attn:state=idle -->")
			converse(app, run, string(day.SessionID), "Remember the day's decision.", "Keep the reasons beside the decision.")
			var handoff protocol.CrewHandoffResult
			closed := s.Run(testworld.Invocation{Session: string(day.SessionID), Args: []string{"handoff", "-m", "Dear successor, keep the reasons.", "--json"}})
			closed.JSON(t, &handoff)
			if closed.Code != 0 || handoff.SessionID != nil {
				t.Fatalf("close crew day: %+v, %+v", closed, handoff)
			}
			testworld.AwaitTaskDone(app, "conversation_keep")
			target := string(day.SessionID)
			letter := filepath.Base(handoff.Path)
			s.Stop()
			s.Start()
			if agent == fakeagent.Claude {
				list := s.Attn("conversation", "list")
				requireStdout(t, list, "1 kept", "crew letter trellis "+letter)
				fmt.Printf("$ attn conversation list\n%s", list.Stdout)
				var listed protocol.KeptConversationListResult
				s.Attn("conversation", "list", "--json").JSON(t, &listed)
				if len(listed.Rows) != 1 || len(listed.Rows[0].CrewLetters) != 1 || listed.Rows[0].CrewLetters[0].Filename != letter || listed.Rows[0].CrewLetters[0].OccurredAt.IsZero() {
					t.Fatalf("letter reference = %+v, want the filed letter %s with its date", listed, letter)
				}
				paths, err := filepath.Glob(filepath.Join(s.Dir, "toolhome", ".claude", "projects", "*", run.ConversationID+".jsonl"))
				if err != nil || len(paths) != 1 {
					t.Fatalf("Claude source transcript: %v, %v", paths, err)
				}
				if err := os.Remove(paths[0]); err != nil {
					t.Fatal(err)
				}
				for _, pass := range []string{"source-removed", "past-grace"} {
					keepPassAfterAnotherSessionCloses(t, s, pass)
				}
				list = s.Attn("conversation", "list")
				requireStdout(t, list, "1 kept", "crew letter trellis "+letter)
				fmt.Printf("$ attn conversation list (source removed, two keep passes)\n%s", list.Stdout)
				refused := s.Attn("conversation", "forget", target)
				if refused.Code == 0 || !strings.Contains(refused.Stderr, "trellis "+letter) {
					t.Fatalf("forget a crew day's transcript: %+v", refused)
				}
			}
			read := s.Attn("session", "transcript", target)
			requireStdout(t, read, "Remember the day's decision.", "Keep the reasons beside the decision.")
			fmt.Printf("$ attn session transcript %s (%s, closed day)\n%s", target, agent, read.Stdout)
			s.Stop()
			s.Start()
			read = s.Attn("session", "transcript", target)
			requireStdout(t, read, "Keep the reasons beside the decision.")
			if agent == fakeagent.Claude {
				filed, err := os.ReadFile(handoff.Path)
				if err != nil {
					t.Fatal(err)
				}
				requireStdout(t, s.Attn("conversation", "forget", target, "--unlink-crew-letters"), "trellis "+letter, "letters are unchanged")
				if kept, err := os.ReadFile(handoff.Path); err != nil || string(kept) != string(filed) {
					t.Fatalf("forgetting the transcript changed the letter: %q, %v", kept, err)
				}
				if _, err := os.Stat(handoff.Path + ".json"); !os.IsNotExist(err) {
					t.Fatalf("the letter's session record survived the unlink: %v", err)
				}
			}
		})
	}
}

func awaitAgentAvailable(app *testworld.Peer, agent fakeagent.Harness) {
	app.T.Helper()
	testworld.Await(app, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
		h, ok := testworld.FindHarness(m.Harnesses, string(agent))
		return ok && slices.ContainsFunc([]*protocol.HarnessAdapter{h.Terminal, h.Chat}, func(a *protocol.HarnessAdapter) bool {
			return a != nil && a.Offered && a.Installation == protocol.HarnessInstallationInstalled
		})
	})
}
