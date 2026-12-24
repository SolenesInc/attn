package enginecompare_test

import (
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

var instanceInPath = regexp.MustCompile(`d-[0-9a-f]{32}`)

// readableByOthers starts the daemon with a shell running in a fresh folder, and lists what in the folder others than
// the user may read, with the daemon instance in a path left out.
func readableByOthers(t *testing.T, binary string) map[string]fs.FileMode {
	s := testworld.NewStack(t)
	s.StartBinary(binary)
	app := s.App()
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("modes"))
	app.TypeLine(shell, "echo modes-$((40+2))")
	app.AwaitScreen(shell, "modes-42")
	for _, database := range []string{"home.db", "home.db-wal", "home.db-shm", "machine.db"} {
		assertMode(t, filepath.Join(s.Dir, database), 0o600)
	}
	open := map[string]fs.FileMode{}
	err := filepath.WalkDir(s.Dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		if info.Mode().Perm()&0o077 != 0 {
			rel, _ := filepath.Rel(s.Dir, path)
			open[instanceInPath.ReplaceAllString(rel, "d-*")] = info.Mode()
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return open
}

func assertMode(t *testing.T, path string, want fs.FileMode) {
	t.Helper()
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if got := info.Mode().Perm(); got != want {
		t.Errorf("%s is %v, want %v", filepath.Base(path), got, want)
	}
}

func TestTheRustDaemonLeavesNothingInItsDataFolderReadableThatGoKeepsPrivate(t *testing.T) {
	rust := setting(t, "ATTN_COMPARE_ATTN")
	var goOpen map[string]fs.FileMode
	t.Run("go", func(t *testing.T) { goOpen = readableByOthers(t, testworld.AttnBinary(t)) })
	t.Run("rust", func(t *testing.T) {
		for _, path := range slices.Sorted(maps.Keys(readableByOthers(t, rust))) {
			if _, alsoGo := goOpen[path]; !alsoGo {
				t.Errorf("%s is readable by others, and Go keeps it private", path)
			}
		}
	})
}
