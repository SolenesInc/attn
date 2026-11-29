package main

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/notebook"
)

func TestInstanceCleanStartsTheNextInstanceWithAnEmptyNotebook(t *testing.T) {
	root, err := os.MkdirTemp("/tmp", "notebook-clean-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(root) })
	t.Setenv("ATTN_HARNESS_DATA_DIR", root)
	t.Setenv("ATTN_HARNESS_CONTROL_ROOT", filepath.Join(root, "masters"))
	own := notebook.DefaultRoot(root, "clean")
	configured := own + "-work"
	for _, chief := range []string{filepath.Join(own, "crew", "chief"), filepath.Join(own, "crew", "chief-2"), filepath.Join(configured, "crew", "chief")} {
		if err := os.MkdirAll(chief, 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(chief, "CHARTER.md"), []byte("# Chief\n"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	resolved := instanceResolved{Instance: "clean", Label: "clean", DataDir: filepath.Join(root, "data"), Socket: filepath.Join(root, "data", "attn.sock"), AppPath: filepath.Join(root, "absent-app"), AppLocalData: filepath.Join(root, "app-data"), AppLock: filepath.Join(root, "app.lock"), Notebook: own}
	var output bytes.Buffer
	if err := cleanInstance(&output, resolved); err != nil {
		t.Fatalf("clean: %v\n%s", err, output.String())
	}
	if _, err := os.Stat(own); !os.IsNotExist(err) {
		t.Fatalf("the cleaned instance's Notebook %s remains (%v), so its next home starts with the old crew homes:\n%s", own, err, output.String())
	}
	if _, err := os.Stat(filepath.Join(configured, "crew", "chief", "CHARTER.md")); err != nil {
		t.Fatalf("clean removed %s, a Notebook folder a profile's notebook.root names: %v", configured, err)
	}
	if err := cleanInstance(&output, resolved); err != nil {
		t.Fatalf("repeat clean: %v", err)
	}
}

func TestInstanceCleanNeverResolvesProductionsNotebook(t *testing.T) {
	if got := resolveInstance("").Notebook; got != "" {
		t.Fatalf("production resolves Notebook %q for clean to remove, want none", got)
	}
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	if got, want := resolveInstance("agent7").Notebook, notebook.DefaultRoot(home, "agent7"); got != want {
		t.Fatalf("agent7 resolves Notebook %q, want its default %q", got, want)
	}
}
