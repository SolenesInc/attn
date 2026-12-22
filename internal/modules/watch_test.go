package modules_test

import (
	"context"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/stepclock"
)

// FSEvents may report a change after the home has read it, so from outside the home a take that an
// editor's copy started looks like one that a late event started. The paths a watch reports tell them apart.
func TestAModulesWatchReportsOnlyWhatIsPartOfTheModule(t *testing.T) {
	profile := t.TempDir()
	folder := filepath.Join(profile, "board")
	save := func(names ...string) {
		t.Helper()
		for _, name := range names {
			path := filepath.Join(profile, name)
			if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, []byte(name), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
	save("board/board.luau", "board/parts/row.luau")
	clock := stepclock.New()
	reports := make(chan []string, 1)
	watcher, err := notebook.NewWatcher(clock, folder, modules.WatchedPath, func(paths []string) { reports <- paths })
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = watcher.Close() })

	save("board/.DS_Store", "board/notes~", "board/#notes#", "board/.git/HEAD", "board/parts/.row.luau.swp", "board/parts/row.luau~", ".files/board/paste.txt", ".data/board/notes.json")
	save("board/.luaurc")
	ctx, cancel := context.WithTimeout(t.Context(), fakeagent.HangGuard)
	defer cancel()
	reported := map[string]bool{}
	for !reported[".luaurc"] {
		if !clock.AwaitArmed(ctx, notebook.WatchDebounceTimer) {
			t.Fatalf("the watch reported %q and never the save of .luaurc", slices.Sorted(maps.Keys(reported)))
		}
		clock.Fire(notebook.WatchDebounceTimer)
		for _, path := range <-reports {
			reported[path] = true
		}
	}
	for path := range reported {
		if !slices.Contains([]string{".", ".luaurc", "board.luau", "parts", "parts/row.luau"}, path) {
			t.Errorf("the watch reported %q, which is no part of the module", path)
		}
	}
}
