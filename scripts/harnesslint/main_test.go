package main

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/harness/builtinfacts"
)

func TestBuiltinHarnessIDsMatchRegistry(t *testing.T) {
	registered := builtinfacts.IDs()
	want := make([]string, len(registered))
	for i, id := range registered {
		want[i] = string(id)
	}
	got := slices.Clone(builtinHarnessIDs)
	slices.Sort(want)
	slices.Sort(got)
	if !slices.Equal(got, want) {
		t.Fatalf("builtinHarnessIDs %v does not match builtinfacts.IDs() %v", got, want)
	}
}

func TestOnlyAllowedImportersReachThePort(t *testing.T) {
	for _, tc := range []struct {
		file    string
		allowed bool
	}{
		{"internal/daemon/sdk.go", false},
		{"cmd/attnd/main.go", false},
		{"cmd/attnd/vision_check.go", true},
		{"internal/sdkparity/portdriver/driver.go", true},
		{"internal/harness/internal/claude/discovery.go", true},
	} {
		t.Run(tc.file, func(t *testing.T) {
			t.Chdir(repoWithPortImporter(t, tc.file))
			err := run(false, false, false)
			if tc.allowed && err != nil {
				t.Fatalf("harnesslint refused an allowed importer of internal/claudesdk:\n%v", err)
			}
			if !tc.allowed && (err == nil || !strings.Contains(err.Error(), tc.file+": imports the adapter package example.com/repo/internal/claudesdk")) {
				t.Fatalf("harnesslint let %s import internal/claudesdk; got %v", tc.file, err)
			}
		})
	}
}

func repoWithPortImporter(t *testing.T, importer string) string {
	t.Helper()
	root := t.TempDir()
	pkg := filepath.Base(filepath.Dir(importer))
	if strings.HasPrefix(importer, "cmd/") {
		pkg = "main"
	}
	files := map[string]string{
		"go.mod":                    "module example.com/repo\n\ngo 1.24\n",
		listFile:                    "",
		allowFile:                   "",
		"internal/claudesdk/sdk.go": "package claudesdk\n\nfunc Query() {}\n",
		importer:                    "package " + pkg + "\n\nimport \"example.com/repo/internal/claudesdk\"\n\nfunc start() { claudesdk.Query() }\n",
	}
	for name, content := range files {
		path := filepath.Join(root, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	for _, dir := range appRoots {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	return root
}
