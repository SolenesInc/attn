//go:build !darwin

package notebook

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/stepclock"
)

func TestNewFileWatcherWatchesOnlyParentDir(t *testing.T) {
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
	replaceFile(t, target, "external edit\n")
	ctx, cancel := context.WithTimeout(t.Context(), fakeagent.HangGuard)
	defer cancel()
	if !clock.AwaitArmed(ctx, WatchDebounceTimer) {
		t.Fatal("debounce timer never armed after external edit")
	}
	clock.Fire(WatchDebounceTimer)

	select {
	case got := <-changes:
		if !slices.Equal(got, []string{"target.md"}) {
			t.Fatalf("change = %v, want only [target.md]", got)
		}
	case <-ctx.Done():
		t.Fatal("timed out waiting for external change to target.md")
	}

	if got := nb.watcher.WatchList(); !slices.Equal(got, []string{dir}) {
		t.Fatalf("WatchList() after subdir creation = %v, want only [%s]", got, dir)
	}
}

func TestFileWatcherSuppressesSelfWrites(t *testing.T) {
	target := filepath.Join(t.TempDir(), "target.md")
	synctest.Test(t, func(t *testing.T) {
		backend := make(sentEvents)
		var changes [][]string
		w := &Watcher{
			root:       filepath.Dir(target),
			onlyFile:   filepath.Base(target),
			cleanPath:  func(rel string) (string, error) { return rel, nil },
			onChange:   func(paths []string) { changes = append(changes, paths) },
			backend:    backend,
			selfWrites: make(map[string]selfWriteRecord),
			closing:    make(chan struct{}),
			ended:      make(chan struct{}),
			loopDone:   make(chan struct{}),
		}
		go w.loop()
		defer func() { _ = w.Close() }()
		passDebounce := func() {
			time.Sleep(WatchDebounce)
			synctest.Wait()
		}

		w.Mutate(func() []SelfWrite {
			body := []byte("self write\n")
			if err := os.WriteFile(target, body, 0o644); err != nil {
				t.Fatal(err)
			}
			return []SelfWrite{{Rel: "target.md", Hash: Hash(body)}}
		})
		backend <- treeEvent{Path: target}
		passDebounce()
		backend <- treeEvent{Path: target}
		passDebounce()
		if len(changes) != 0 {
			t.Fatalf("self write leaked: %v", changes)
		}

		replaceFile(t, target, "external edit\n")
		backend <- treeEvent{Path: target}
		passDebounce()
		if len(changes) != 1 || !slices.Equal(changes[0], []string{"target.md"}) {
			t.Fatalf("changes after external edit = %v, want only [target.md]", changes)
		}
	})
}

type sentEvents chan treeEvent

func (e sentEvents) events() <-chan treeEvent { return e }

func (e sentEvents) Close() error {
	close(e)
	return nil
}

func replaceFile(t *testing.T, path, content string) {
	t.Helper()
	stage := filepath.Join(t.TempDir(), "stage.md")
	if err := os.WriteFile(stage, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(stage, path); err != nil {
		t.Fatal(err)
	}
}
