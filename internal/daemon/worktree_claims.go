package daemon

import (
	"context"
	"os"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/pausepoint"
)

type worktreeClaimKind uint8

const (
	worktreeClaimRemoving worktreeClaimKind = iota + 1
	worktreeClaimRestoring
	worktreeClaimDiscarding
	worktreeClaimSettling
)

type worktreeClaim struct {
	kind worktreeClaimKind
	done chan struct{}
}

type worktreeClaims struct {
	mu    sync.Mutex
	roots map[string]worktreeClaim
}

func (w *worktreeClaims) claim(ctx context.Context, root string, kind worktreeClaimKind) (func(), error) {
	root = localMachine().canonicalize(root).path
	for {
		w.mu.Lock()
		held, busy := w.roots[root]
		if !busy {
			if w.roots == nil {
				w.roots = make(map[string]worktreeClaim)
			}
			done := make(chan struct{})
			w.roots[root] = worktreeClaim{kind: kind, done: done}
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
		case <-held.done:
		case <-ctx.Done():
			return nil, context.Cause(ctx)
		}
	}
}

func (w *worktreeClaims) coveringRestore(dir string) <-chan struct{} {
	dir = localMachine().canonicalize(dir).path
	w.mu.Lock()
	defer w.mu.Unlock()
	for root, claim := range w.roots {
		if claim.kind == worktreeClaimRestoring && pathAtOrBelow(dir, root) {
			return claim.done
		}
	}
	return nil
}

func (w *worktreeClaims) awaitRestore(ctx context.Context, dir string) error {
	for {
		done := w.coveringRestore(dir)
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

func pathAtOrBelow(dir, root string) bool {
	if dir == "" || root == "" {
		return false
	}
	if dir == root {
		return true
	}
	if root == string(os.PathSeparator) {
		return strings.HasPrefix(dir, root)
	}
	return strings.HasPrefix(dir, root+string(os.PathSeparator))
}
