package daemon

import (
	"context"
	"os"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/pausepoint"
)

type worktreeClaims struct {
	mu    sync.Mutex
	roots map[string]chan struct{}
}

func (w *worktreeClaims) claim(ctx context.Context, root string) (func(), error) {
	root = localMachine().canonicalize(root).path
	for {
		w.mu.Lock()
		held, busy := w.roots[root]
		if !busy {
			if w.roots == nil {
				w.roots = make(map[string]chan struct{})
			}
			done := make(chan struct{})
			w.roots[root] = done
			w.mu.Unlock()
			return func() {
				w.mu.Lock()
				delete(w.roots, root)
				w.mu.Unlock()
				close(done)
			}, nil
		}
		w.mu.Unlock()
		pausepoint.At(pausepoint.WorktreeClaimAwaited)
		select {
		case <-held:
		case <-ctx.Done():
			return nil, context.Cause(ctx)
		}
	}
}

func (w *worktreeClaims) covering(dir string) <-chan struct{} {
	dir = localMachine().canonicalize(dir).path
	w.mu.Lock()
	defer w.mu.Unlock()
	for root, done := range w.roots {
		if dir == root || strings.HasPrefix(dir, root+string(os.PathSeparator)) {
			return done
		}
	}
	return nil
}

func (w *worktreeClaims) await(ctx context.Context, dir string) error {
	for {
		done := w.covering(dir)
		if done == nil {
			return nil
		}
		pausepoint.At(pausepoint.WorktreeReturnAwaited)
		select {
		case <-done:
		case <-ctx.Done():
			return context.Cause(ctx)
		}
	}
}
