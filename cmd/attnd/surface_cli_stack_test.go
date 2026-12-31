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

func TestSurfaceCLIOpensSubmitsToInboxAndPrintsPlainFormOutsideAttn(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	if res := s.Run(testworld.Invocation{Args: []string{"settings", "set", "modules_enabled", "true"}}); res.Code != 0 {
		t.Fatalf("enable modules_enabled: code=%d stdout=%q stderr=%q", res.Code, res.Stdout, res.Stderr)
	}

	asker := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	agent := s.Launched(asker)
	app.TypeLine(asker, "open the release check surface")
	agent.Prompted()
	agent.Reply("Opening the release check form. <!-- attn:state=waiting_input -->")

	file := filepath.Join(t.TempDir(), "release.surface.json")
	doc := `{
		"title": "Release check",
		"nodes": [
			{"id": "f", "k": "form", "p": {"submit": "Send"}, "c": [
				{"id": "target", "k": "choice", "p": {"label": "Target", "options": ["canary", "prod"], "value": "canary", "recommended": "canary"}},
				{"id": "notes", "k": "field", "p": {"label": "Notes", "placeholder": "Optional notes"}},
				{"id": "announce", "k": "check", "p": {"label": "Post changelog", "checked": true}}
			]}
		]
	}`
	if err := os.WriteFile(file, []byte(doc), 0o644); err != nil {
		t.Fatal(err)
	}

	mark := len(app.Log())
	openRes := s.Run(testworld.Invocation{Args: []string{"surface", "open", file, "--json"}, Session: asker})
	if openRes.Code != 0 {
		t.Fatalf("attn surface open failed: code=%d stdout=%q stderr=%q", openRes.Code, openRes.Stdout, openRes.Stderr)
	}
	var opened protocol.SurfaceOpenResult
	if err := json.Unmarshal([]byte(openRes.Stdout), &opened); err != nil {
		t.Fatalf("decode open result: %v (%s)", err, openRes.Stdout)
	}
	if !strings.HasPrefix(opened.Surface, "sf-") || opened.Nodes != 4 {
		t.Fatalf("unexpected open result: %+v", opened)
	}

	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "_surface" && slices.ContainsFunc(m.Changes, func(c protocol.ModuleDataChange) bool {
			return len(c.Path) >= 3 && c.Path[0] == opened.Surface && c.Path[1] == "nodes" && c.Path[2] == "f"
		})
	})

	actMark := len(app.Log())
	app.Send(protocol.SurfaceActionMessage{
		Cmd:       protocol.CmdSurfaceAction,
		ProfileID: protocol.ProfileID(app.SelectedProfile()),
		Surface:   opened.Surface,
		Action:    "submit",
		NodeID:    "f",
		RunID:     "cli-run-1",
		RequestID: protocol.Ptr("cli-req-1"),
		Args: protocol.RecordUnknown{
			"surface": opened.Surface,
			"id":      "f",
			"values": map[string]any{
				"target":   "prod",
				"notes":    "Ready to ship",
				"announce": true,
			},
		},
	})
	actRes := testworld.AwaitSince(app, actMark, protocol.EventSurfaceActionResult, func(m protocol.SurfaceActionResultEvent) bool {
		return protocol.Deref(m.RequestID) == "cli-req-1"
	})
	if !actRes.Success || actRes.Outcome == nil || *actRes.Outcome != protocol.ModuleCommandOutcomeOk {
		t.Fatalf("surface_action result = %+v, want ok", actRes)
	}

	typed := agent.Prompted()
	for _, want := range []string{"Release check", "prod", "Ready to ship"} {
		if !strings.Contains(typed, want) {
			t.Fatalf("expected submitted value %q delivered to session inbox/prompt, got:\n%s", want, typed)
		}
	}
	readRes := s.Run(testworld.Invocation{Args: []string{"surface", "read", opened.Surface, "--json"}, Session: asker})
	if readRes.Code != 0 || !strings.Contains(readRes.Stdout, "Ready to ship") {
		t.Fatalf("attn surface read failed or missing answers: code=%d stdout=%q stderr=%q", readRes.Code, readRes.Stdout, readRes.Stderr)
	}

	offlineDir := s.Path("offline")
	if err := os.MkdirAll(offlineDir, 0o755); err != nil {
		t.Fatal(err)
	}
	offlineRes := s.Run(testworld.Invocation{
		Args: []string{"surface", "open", file},
		Env: []string{
			"ATTN_INSTANCE=offline-test",
			"ATTN_SOCKET=" + filepath.Join(offlineDir, "missing.sock"),
			"ATTN_DATA_DIR=" + offlineDir,
			"ATTN_SESSION_ID=",
		},
	})
	if offlineRes.Code != 0 {
		t.Fatalf("offline attn surface open failed: code=%d stdout=%q stderr=%q", offlineRes.Code, offlineRes.Stdout, offlineRes.Stderr)
	}
	for _, want := range []string{"Target", "1. (*) canary (recommended)", "2. ( ) prod", "Notes", "> Optional notes", "[x] Post changelog", "(Send)"} {
		if !strings.Contains(offlineRes.Stdout, want) {
			t.Errorf("offline plain form missing %q:\n%s", want, offlineRes.Stdout)
		}
	}
}

func TestSurfaceCLIFileOpenWithoutSessionPrintsPlainForm(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithoutAgentKit())
	s.Start()
	if res := s.Run(testworld.Invocation{Args: []string{"settings", "set", "modules_enabled", "true"}}); res.Code != 0 {
		t.Fatalf("enable modules_enabled: code=%d stdout=%q stderr=%q", res.Code, res.Stdout, res.Stderr)
	}

	file := filepath.Join(t.TempDir(), "plain.surface.json")
	doc := `{"title":"Cron report","nodes":[{"id":"fa","k":"facts","p":{"rows":[["Status","ok"]]}}]}`
	if err := os.WriteFile(file, []byte(doc), 0o644); err != nil {
		t.Fatal(err)
	}

	res := s.Run(testworld.Invocation{
		Args: []string{"surface", "open", file},
		Env:  []string{"ATTN_SESSION_ID="},
	})
	if res.Code != 0 {
		t.Fatalf("surface open without session failed: code=%d stdout=%q stderr=%q", res.Code, res.Stdout, res.Stderr)
	}
	if !strings.Contains(res.Stdout, "Status: ok") {
		t.Fatalf("expected plain form when opening file without session, got:\n%s", res.Stdout)
	}

	lsRes := s.Run(testworld.Invocation{Args: []string{"surface", "ls", "--json"}})
	if lsRes.Code != 0 {
		t.Fatalf("surface ls failed: code=%d stderr=%q", lsRes.Code, lsRes.Stderr)
	}
	var listed protocol.SurfaceListResult
	if err := json.Unmarshal([]byte(lsRes.Stdout), &listed); err != nil {
		t.Fatalf("decode surface ls: %v (%s)", err, lsRes.Stdout)
	}
	if len(listed.Surfaces) != 0 {
		t.Fatalf("expected 0 open surfaces after sessionless file open, got %+v", listed.Surfaces)
	}
}
