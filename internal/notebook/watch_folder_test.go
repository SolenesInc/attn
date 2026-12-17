package notebook

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/stepclock"
)

func TestLinkedTargetResolvesRelativeSymlinkUnderSymlinkedParentWhenTargetMissing(t *testing.T) {
	realRoot, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	nested := filepath.Join(realRoot, "real", "nested")
	if err := os.MkdirAll(nested, 0o755); err != nil {
		t.Fatal(err)
	}
	alias := filepath.Join(realRoot, "alias")
	if err := os.Symlink(nested, alias); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(alias, "view")
	if err := os.Symlink(filepath.Join("..", "missing-target"), link); err != nil {
		t.Fatal(err)
	}

	got, ok := linkedTarget(link)
	want := filepath.Join(realRoot, "real", "missing-target")
	if !ok || got != want {
		t.Fatalf("linkedTarget(%s) = %q, %v; want %q, true", link, got, ok, want)
	}
}

func TestFolderWatcherWithNilReportWatchesDanglingRelativeSymlinkUnderSymlinkedParent(t *testing.T) {
	(&folderBackend{}).failed(errors.New("ignored when report is nil"))

	realRoot, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	nested := filepath.Join(realRoot, "real", "nested")
	if err := os.MkdirAll(nested, 0o755); err != nil {
		t.Fatal(err)
	}
	alias := filepath.Join(realRoot, "alias")
	if err := os.Symlink(nested, alias); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(alias, "view")
	if err := os.Symlink(filepath.Join("..", "missing-target"), link); err != nil {
		t.Fatal(err)
	}

	clock := stepclock.New()
	changes := make(chan struct{}, 4)
	w := NewFolderWatcher(clock, link, "view.md", func() {
		changes <- struct{}{}
	}, nil)
	defer func() { _ = w.Close() }()

	ctx, cancel := context.WithTimeout(t.Context(), fakeagent.HangGuard)
	defer cancel()
	before := clock.Armings()

	target := filepath.Join(realRoot, "real", "missing-target")
	if err := os.MkdirAll(target, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(target, "view.md"), []byte("# Ready\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if !clock.AwaitArmedSince(ctx, WatchDebounceTimer, before) {
		t.Fatal("folder watcher never noticed the physical target created for a relative symlink under a symlinked parent")
	}
	clock.Fire(WatchDebounceTimer)

	select {
	case <-changes:
	case <-ctx.Done():
		t.Fatal("timed out waiting for folder watcher change callback")
	}
}

func TestFolderWatcherTracksMissingEntriesAndDropsRemovedReferences(t *testing.T) {
	folder := t.TempDir()
	data := filepath.Join(folder, "data")
	rows := filepath.Join(data, "rows.json")
	main := filepath.Join(folder, "view.md")
	build := filepath.Join(folder, "build")
	if err := os.Mkdir(build, 0o755); err != nil {
		t.Fatal(err)
	}
	clock := stepclock.New()
	changed := make(chan struct{})
	w := NewFolderWatcher(clock, folder, "view.md", func() { changed <- struct{}{} }, func(err error) { t.Error(err) })
	defer w.Close()
	ctx, cancel := context.WithTimeout(t.Context(), fakeagent.HangGuard)
	defer cancel()
	change := func(edit func() error) {
		t.Helper()
		before := clock.Armings()
		if err := edit(); err != nil {
			t.Fatal(err)
		}
		if !clock.AwaitArmedSince(ctx, WatchDebounceTimer, before) {
			t.Fatal("no debounce after changing a watched entry")
		}
		clock.Fire(WatchDebounceTimer)
		select {
		case <-changed:
		case <-ctx.Done():
			t.Fatal("no change callback")
		}
	}
	checkScope := func(paths ...string) {
		t.Helper()
		b := w.backend
		b.mu.Lock()
		defer b.mu.Unlock()
		want := map[string]bool{}
		for _, path := range paths {
			want[fileWatchKey(path)] = true
			if _, ok := b.entries[path]; !ok {
				t.Errorf("no watch for %s", path)
			}
		}
		if len(b.entries) != len(paths) {
			t.Errorf("watching %v, want only %v", b.entries, paths)
		}
		for key := range b.watches {
			if !want[key] {
				t.Errorf("unexpected native watch on %s", key)
			}
		}
	}
	stage := filepath.Join(t.TempDir(), "staged")
	if err := os.WriteFile(stage, []byte("# View"), 0o644); err != nil {
		t.Fatal(err)
	}
	change(func() error { return os.Rename(stage, main) })
	w.SetFiles([]string{rows})
	checkScope(folder, main, data)
	change(func() error { return os.Mkdir(data, 0o755) })
	checkScope(folder, main, data, rows)
	change(func() error { return os.WriteFile(rows, []byte("[]"), 0o644) })
	w.SetFiles(nil)
	checkScope(folder, main)
}
