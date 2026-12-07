package main_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAgentsNotebookEditIsAppliedOrSuggestedAsThePolicySaysThroughTheCLIAndTheTool(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	session := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	tools := claudeToolEndpoint(t, s.LaunchedCarrying(app.Terminal(session)))
	root := filepath.Join(s.Dir, "notebook")

	type surface func(path, old, replacement string) (protocol.NotebookEditResult, string)
	surfaces := []struct {
		name string
		edit surface
	}{
		{"cli", func(path, old, replacement string) (protocol.NotebookEditResult, string) {
			var edited protocol.NotebookEditResult
			got := s.Run(testworld.Invocation{Session: session, Args: []string{"notebook", "edit", path, "--old", old, "--new", replacement, "--json"}})
			if got.Code != 0 {
				return edited, got.Stderr
			}
			got.JSON(t, &edited)
			return edited, ""
		}},
		{"tool", func(path, old, replacement string) (protocol.NotebookEditResult, string) {
			var edited protocol.NotebookEditResult
			answer := tools.call(t, "notebook_edit", map[string]any{"path": path, "old": old, "new": replacement})
			if answer.IsError {
				return edited, answer.Text
			}
			if err := json.Unmarshal(answer.Structured, &edited); err != nil {
				t.Fatalf("notebook_edit answered %s: %v", answer.Structured, err)
			}
			return edited, ""
		}},
	}
	for _, surface := range surfaces {
		t.Run(surface.name, func(t *testing.T) {
			rel := surface.name + ".md"
			path := filepath.Join(root, rel)
			writeFile(t, path, "The quick brown fox jumps over the lazy dog. And the end, the end.\n", 0o644)
			app.Send(protocol.LiveDocOpenMessage{Cmd: protocol.CmdLiveDocOpen, Path: rel, RequestID: protocol.Ptr("open-" + rel)})
			opened := testworld.Await(app, protocol.EventLiveDocSnapshot, func(m protocol.LiveDocSnapshotMessage) bool {
				return protocol.Deref(m.RequestID) == "open-"+rel
			})
			if !opened.Success {
				t.Fatalf("open %s: %s", rel, protocol.Deref(opened.Error))
			}
			next := func() protocol.LiveDocEntry {
				t.Helper()
				return testworld.Await(app, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
					return m.Doc == protocol.Deref(opened.Doc)
				}).Entries[0]
			}
			bySession := func(author protocol.LiveDocAuthor) bool {
				return author.Kind == "agent" && protocol.Deref(author.SessionID) == session
			}

			for _, step := range []struct {
				policy, old, replacement string
				want                     protocol.NotebookEditOutcome
			}{
				{"apply_all", "quick", "slow", protocol.NotebookEditOutcomeApplied},
				{"suggest_all", "lazy", "sleepy", protocol.NotebookEditOutcomeSuggested},
				{"suggest_on_yours", "slow brown", "swift brown", protocol.NotebookEditOutcomeSuggested},
				{"suggest_on_yours", "slow", "swift", protocol.NotebookEditOutcomeApplied},
			} {
				requireStdout(t, s.Attn("settings", "set", "notebook.agent_edits", step.policy), step.policy)
				edited, refusal := surface.edit(path, step.old, step.replacement)
				if refusal != "" || edited.Outcome != step.want || edited.RelPath != rel {
					t.Fatalf("under %s, replacing %q answered %+v %s, want %s in %s", step.policy, step.old, edited, refusal, step.want, rel)
				}
				entry := next()
				switch step.want {
				case protocol.NotebookEditOutcomeApplied:
					if entry.Kind != "splices" || entry.Edit == nil || !bySession(entry.Edit.Author) || protocol.Deref(entry.Edit.Reviewed) {
						t.Fatalf("under %s the editor got %+v, want an unreviewed edit by %s", step.policy, entry, session)
					}
					if file, err := os.ReadFile(path); err != nil || !strings.Contains(string(file), step.replacement) {
						t.Fatalf("under %s the edit answered applied while the file held %q (%v)", step.policy, file, err)
					}
				case protocol.NotebookEditOutcomeSuggested:
					suggestion := entry.Suggestion
					if entry.Kind != "suggest" || suggestion == nil || !bySession(suggestion.Author) || suggestion.Asked != step.old || !slices.Equal(suggestion.Alternatives, []string{step.replacement}) || suggestion.ID != protocol.Deref(edited.Suggestion) {
						t.Fatalf("under %s the editor got %+v, want %s's suggestion %s of %q for %q", step.policy, entry, session, protocol.Deref(edited.Suggestion), step.replacement, step.old)
					}
					if file, err := os.ReadFile(path); err != nil || strings.Contains(string(file), step.replacement) {
						t.Fatalf("under %s the suggestion changed the file to %q (%v)", step.policy, file, err)
					}
				}
				t.Logf("%s under %s: %q -> %q answered %s", surface.name, step.policy, step.old, step.replacement, edited.Outcome)
			}

			for old, want := range map[string]string{"the end": "more than once", "a purple fox": "does not hold the passage"} {
				if edited, refusal := surface.edit(path, old, "x"); !strings.Contains(refusal, want) {
					t.Fatalf("replacing %q answered %+v %q, want a refusal saying %q", old, edited, refusal, want)
				} else {
					t.Logf("%s refused %q: %s", surface.name, old, strings.TrimSpace(refusal))
				}
			}

			requireStdout(t, s.Attn("settings", "set", "notebook.agent_edits", "apply_all"), "apply_all")
			if edited, refusal := surface.edit(path, " jumps", ""); refusal != "" || edited.Outcome != protocol.NotebookEditOutcomeApplied {
				t.Fatalf("an empty new answered %+v %s, want the passage deleted", edited, refusal)
			}
			next()
			if file, err := os.ReadFile(path); err != nil || strings.Contains(string(file), "jumps") {
				t.Fatalf("an empty new left the file %q (%v), want the passage deleted", file, err)
			} else {
				t.Logf("%s deleted \" jumps\" with an empty new: %q", surface.name, file)
			}
			app.Send(protocol.LiveDocCloseMessage{Cmd: protocol.CmdLiveDocClose, Doc: protocol.Deref(opened.Doc), Client: protocol.Deref(opened.Client)})
		})
	}

	t.Run("cli without new", func(t *testing.T) {
		path := filepath.Join(root, "without-new.md")
		before := []byte("The quick brown fox jumps over the lazy dog.\n")
		writeFile(t, path, string(before), 0o644)
		got := s.Run(testworld.Invocation{Session: session, Args: []string{"notebook", "edit", path, "--old", "fox", "--json"}})
		if after, err := os.ReadFile(path); err != nil || string(after) != string(before) {
			t.Fatalf("an edit without --new changed the note from %q to %q (%v)", before, after, err)
		}
		if got.Code == 0 || !strings.Contains(got.Stderr, "--new is required") {
			t.Fatalf("an edit without --new exited %d with %q %q, want a refusal saying --new is required", got.Code, got.Stdout, got.Stderr)
		}
		t.Logf("cli refused a missing --new: %s", strings.TrimSpace(got.Stderr))
	})
}
