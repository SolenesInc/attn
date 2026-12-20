package daemon_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func neverSeenFolder(t *testing.T, w *world, h fakeagent.Harness, folder string) {
	t.Helper()
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	if h == fakeagent.Codex {
		w.LeaveCodexFolderTrustUnanswered(folder)
		return
	}
	w.AskFolderTrustAtNextBoot()
}

func TestAnAgentTheUserStartsUnderATrustedRootStartsWithNoFolderTrustQuestion(t *testing.T) {
	for _, root := range []struct {
		name   string
		folder func(t *testing.T, w *world) string
	}{
		{"the projects folder", func(t *testing.T, w *world) string { return filepath.Join(projectsFolder(t, w.App()), "scratch") }},
		{"the Notebook", func(t *testing.T, w *world) string { return filepath.Join(w.Dir, "notebook", "drafts") }},
	} {
		for _, h := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
			t.Run(root.name+"/"+string(h), func(t *testing.T) {
				w := newWorld(t, h)
				app := w.App()
				folder := root.folder(t, w)
				neverSeenFolder(t, w, h, folder)

				id := w.Spawn(app, h, folder, func(m *protocol.SpawnSessionMessage) {
					m.InitialPrompt = protocol.Ptr("Tidy the notes.")
				})

				if got := w.Launched(id).Prompted(); got == "" {
					t.Fatalf("the agent was never prompted")
				}
				testworld.AwaitSession(app, id, func(s protocol.Session) bool {
					return s.State == protocol.SessionStateWorking && protocol.Deref(s.StateReason) != "folder_trust_question"
				})
			})
		}
	}
}

func TestADelegationUnderTheProjectsFolderStartsWithNoFolderTrustQuestion(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	folder := filepath.Join(projectsFolder(t, w.App()), "scratch")
	neverSeenFolder(t, w, fakeagent.Claude, folder)

	result, err := w.Client().Delegate(claudeBrief(folder, "scratch", nil))
	if err != nil {
		t.Fatalf("delegating: %v", err)
	}
	if said := protocol.Deref(result.FirstTurnUnconfirmed); said != "" {
		t.Errorf("the first turn went unconfirmed: %s", said)
	}
	if !w.ClaudeFolderTrusted(folder) {
		t.Errorf("Claude's config does not trust %s", folder)
	}
}

func TestAClaudeTheUserStartsWhereAnAgentWorkedStartsWithNoFolderTrustQuestion(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	repo := newRepoAt(t, "shop", shopRemote)
	startConversationIn(w, repo)
	app := w.App()
	w.AskFolderTrustAtNextBoot()

	id := w.Spawn(app, fakeagent.Claude, repo, func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr("Check the code.")
	})

	if got := w.Launched(id).Prompted(); got == "" {
		t.Fatalf("the agent was never prompted")
	}
	if !w.ClaudeFolderTrusted(repo) {
		t.Errorf("Claude's config does not trust %s", repo)
	}
}
