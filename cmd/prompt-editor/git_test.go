package main

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/prompts"
)

func gitTest(t *testing.T, e *editor, args ...string) string {
	t.Helper()
	output, err := gitRead(context.Background(), e.repo, nil, args...)
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(string(output))
}

func commitTest(t *testing.T, e *editor) string {
	t.Helper()
	gitTest(t, e, "add", ".")
	gitTest(t, e, "-c", "user.name=Editor test", "-c", "user.email=editor@example.test", "-c", "maintenance.auto=false", "-c", "gc.auto=0", "commit", "--no-gpg-sign", "-m", "Prompt fixture")
	return gitTest(t, e, "rev-parse", "HEAD")
}

func writeTest(t *testing.T, e *editor, path, text string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(filepath.Join(e.root.Name(), path)), 0755); err != nil {
		t.Fatal(err)
	}
	if err := e.root.WriteFile(path, []byte(text), 0644); err != nil {
		t.Fatal(err)
	}
}

func manifestTest(t *testing.T, e *editor, recipients ...prompts.Recipient) {
	t.Helper()
	data, err := json.Marshal(prompts.Manifest{Version: prompts.ManifestVersion, Recipients: recipients})
	if err != nil {
		t.Fatal(err)
	}
	writeTest(t, e, prompts.ManifestPath, string(data))
}

func TestPageDiffsAgainstTheMergeBaseOfARef(t *testing.T) {
	e := testEditor(t)
	gitTest(t, e, "init", "-b", "next")
	path := "content/crew/v2/new-session.md"
	writeTest(t, e, path, "Wake from the base.\n")
	manifestTest(t, e, prompts.Builtin().Recipients()...)
	base := commitTest(t, e)
	gitTest(t, e, "checkout", "-b", "feature")
	writeTest(t, e, path, "Wake from the feature.\n")
	commitTest(t, e)
	gitTest(t, e, "checkout", "next")
	writeTest(t, e, path, "Wake from the moved base.\n")
	commitTest(t, e)
	gitTest(t, e, "checkout", "feature")
	writeTest(t, e, path, "Wake from disk.\n")
	beforeStatus := gitTest(t, e, "status", "--porcelain")
	w := request(t, e, "page", pageRequest{Event: "crew/new-session", Base: "next"})
	var page pageResponse
	if w.Code != 200 || json.Unmarshal(w.Body.Bytes(), &page) != nil {
		t.Fatalf("page: %d %s", w.Code, w.Body)
	}
	if page.BaseCommit != base || page.Base[path] != "Wake from the base.\n" || page.Sources[path].Text != "Wake from disk.\n" {
		t.Fatalf("page base: %s %q %q", page.BaseCommit, page.Base[path], page.Sources[path].Text)
	}
	if gitTest(t, e, "status", "--porcelain") != beforeStatus {
		t.Fatal("a diff changed the checkout")
	}
	for _, ref := range []string{"--output=/tmp/unwanted", "missing"} {
		if w := request(t, e, "page", pageRequest{Event: "crew/new-session", Base: ref}); w.Code != 422 {
			t.Fatalf("base %s: %d %s", ref, w.Code, w.Body)
		}
	}
}
