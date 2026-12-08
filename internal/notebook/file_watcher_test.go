//go:build !darwin

package notebook

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/stepclock"
)

func TestNewFileWatcherWatchesOnlyParentDirAndSuppressesSelfWrites(t *testing.T) {
	dir := t.TempDir()
	nestedDir := filepath.Join(dir, "sub", "deep")
	if err := os.MkdirAll(nestedDir, 0o755); err != nil {
		t.Fatal(err)
	}
	target := filepath.Join(dir, "target.md")
	if err := os.WriteFile(target, []byte("v1\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	clock := stepclock.New()
	changes := make(chan []string, 4)
	w, err := NewFileWatcher(clock, target, func(paths []string) {
		changes <- paths
	})
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = w.Close() }()

	nb, ok := w.backend.(*notifyBackend)
	if !ok {
		t.Fatalf("expected *notifyBackend, got %T", w.backend)
	}
	if got := nb.watcher.WatchList(); !slices.Equal(got, []string{dir}) {
		t.Fatalf("WatchList() = %v, want only [%s] (non-recursive)", got, dir)
	}

	if err := os.MkdirAll(filepath.Join(dir, "created-subdir"), 0o755); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), fakeagent.HangGuard)
	defer cancel()

	beforeSelf := clock.Armings()
	w.Mutate(func() []SelfWrite {
		body := []byte("self write\n")
		if err := os.WriteFile(target, body, 0o644); err != nil {
			t.Fatal(err)
		}
		return []SelfWrite{{Rel: "target.md", Hash: Hash(body)}}
	})
	if !clock.AwaitArmedSince(ctx, WatchDebounceTimer, beforeSelf) {
		t.Fatal("debounce timer never armed after self write")
	}
	clock.Fire(WatchDebounceTimer)

	beforeExt := clock.Armings()
	stage := filepath.Join(t.TempDir(), "stage.md")
	if err := os.WriteFile(stage, []byte("external edit\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(stage, target); err != nil {
		t.Fatal(err)
	}
	if !clock.AwaitArmedSince(ctx, WatchDebounceTimer, beforeExt) {
		t.Fatal("debounce timer never armed after external edit")
	}
	clock.Fire(WatchDebounceTimer)

	select {
	case got := <-changes:
		if !slices.Equal(got, []string{"target.md"}) {
			t.Fatalf("first change = %v, want only [target.md]", got)
		}
	case <-ctx.Done():
		t.Fatal("timed out waiting for external change to target.md")
	}
	select {
	case extra := <-changes:
		t.Fatalf("unexpected extra change (self write leaked): %v", extra)
	default:
	}

	if got := nb.watcher.WatchList(); !slices.Equal(got, []string{dir}) {
		t.Fatalf("WatchList() after subdir creation = %v, want only [%s]", got, dir)
	}
}
