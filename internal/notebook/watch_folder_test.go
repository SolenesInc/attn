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
	changes := make(chan []string, 4)
	w := NewFolderWatcher(clock, link, func(rel string) (string, error) { return rel, nil }, func(paths []string) {
		changes <- paths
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
