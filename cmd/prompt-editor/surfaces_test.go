package main

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestSurfacesCommandReportsAllPromptSurfaces(t *testing.T) {
	e, err := openEditor("../..")
	if err != nil {
		t.Fatal(err)
	}
	defer e.root.Close()

	code, out := runTestCLI(t, e, "", "surfaces")
	if code != 0 {
		t.Fatalf("surfaces --json exited %d: %s", code, out)
	}
	var report surfacesReport
	if err := json.Unmarshal([]byte(out), &report); err != nil {
		t.Fatalf("decode surfaces report: %v\n%s", err, out)
	}
	seen := map[string]bool{}
	for _, m := range report.Metrics {
		seen[m.Surface] = true
		if m.Chars == 0 {
			t.Errorf("metric %s / %s reported 0 chars", m.Surface, m.Name)
		}
		if limited := m.Limit > 0; m.Surface == "internal/catalog" && limited == strings.HasPrefix(m.Name, "MCP server instructions") {
			t.Errorf("metric %s / %s reports the limit %d; every catalog text but the server instructions has one", m.Surface, m.Name, m.Limit)
		}
	}
	for _, want := range []string{"internal/prompts", "internal/catalog", "internal/modules", "internal/surface", "internal/viewlang"} {
		if !seen[want] {
			t.Errorf("surfaces report omitted %s", want)
		}
	}

	var stdout, stderr bytes.Buffer
	code = runCLI(context.Background(), []string{"--repo", e.repo, "surfaces"}, strings.NewReader(""), &stdout, &stderr)
	text := stdout.String()
	if code != 0 {
		t.Fatalf("surfaces text exited %d: %s", code, stderr.String())
	}
	for _, want := range []string{"Agent-facing prompt surfaces:", "MCP server instructions", "/ 4096 chars", "module guide surface", "surface guide"} {
		if !strings.Contains(text, want) {
			t.Errorf("surfaces text output missing %q:\n%s", want, text)
		}
	}

	fixture := testEditor(t)
	writeRepoFile := func(rel, body string) {
		t.Helper()
		full := filepath.Join(fixture.repo, rel)
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(full, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	gitTest(t, fixture, "init")
	writeRepoFile("internal/prompts/content/note.md", "before\n")
	writeRepoFile("README.md", "before\n")
	base := commitTest(t, fixture)
	writeRepoFile("internal/prompts/content/note.md", "after\n")
	writeRepoFile("internal/modules/extra.md", "new guide\n")
	writeRepoFile("README.md", "after\n")

	code, baseOut := runTestCLI(t, fixture, "", "surfaces", "--base", base)
	if code != 0 {
		t.Fatalf("surfaces --base exited %d: %s", code, baseOut)
	}
	var diffReport surfacesReport
	if err := json.Unmarshal([]byte(baseOut), &diffReport); err != nil {
		t.Fatalf("decode surfaces --base report: %v\n%s", err, baseOut)
	}
	wantFiles := []string{"internal/modules/extra.md", "internal/prompts/content/note.md"}
	if !slices.Equal(diffReport.ChangedFiles, wantFiles) {
		t.Errorf("changed_files = %v, want %v", diffReport.ChangedFiles, wantFiles)
	}
}
