package daemon

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/toolhome"
)

const (
	nativeBuildCachePruneKind    = "native_build_cache_prune"
	nativeBuildCachePruneTimeout = 30 * time.Minute
	nativeBuildCacheWorkspace    = "native"
)

func nativeBuildCacheRoot() (string, error) {
	home, err := toolhome.Dir()
	if err != nil {
		return "", err
	}
	return filepath.Join(home, ".cargo", "attn-native-build"), nil
}

func (d *Daemon) registerNativeBuildCachePrune(runner *jobs.Runner) {
	if err := runner.RegisterCron(nativeBuildCachePruneKind, worktreeSweepInterval(), d.nativeBuildCachePruneHandler, jobs.HandlerConfig{Timeout: nativeBuildCachePruneTimeout}); err != nil {
		d.logf("native build cache: register prune: %v", err)
	}
}

func (d *Daemon) queueNativeBuildCachePrune() {
	queue := d.jobQueueRef()
	if queue == nil {
		return
	}
	if _, err := queue.Enqueue(nativeBuildCachePruneKind, jobs.EnqueueOptions{UniqueKey: jobs.CronKey, RunNow: true}); err != nil {
		d.logf("native build cache: queue a prune: %v", err)
	}
}

func (d *Daemon) nativeBuildCachePruneHandler(ctx context.Context, _ *jobs.Job) (any, error) {
	root, err := nativeBuildCacheRoot()
	if err != nil {
		return nil, err
	}
	removed := pruneNativeBuildCachesOfGoneCheckouts(ctx, root, string(filepath.Separator), d.logf)
	for _, cache := range removed {
		d.logf("native build cache: removed %s; its checkout is gone", cache)
	}
	err = context.Cause(ctx)
	pausepoint.Done(pausepoint.NativeBuildCachePruned, err)
	return map[string]any{"removed": len(removed)}, err
}

func pruneNativeBuildCachesOfGoneCheckouts(ctx context.Context, cacheDir, checkoutDir string, logf func(string, ...any)) []string {
	entries, err := os.ReadDir(cacheDir)
	if err != nil {
		if !errors.Is(err, fs.ErrNotExist) {
			logf("native build cache: reading %s: %v", cacheDir, err)
		}
		return nil
	}
	var removed []string
	for _, entry := range entries {
		if context.Cause(ctx) != nil {
			return removed
		}
		if !entry.IsDir() || entry.Name() == nativeBuildCacheWorkspace {
			continue
		}
		cache := filepath.Join(cacheDir, entry.Name())
		mirrored := filepath.Join(checkoutDir, entry.Name())
		info, statErr := os.Stat(mirrored)
		switch {
		case errors.Is(statErr, fs.ErrNotExist):
			if err := os.RemoveAll(cache); err != nil {
				logf("native build cache: removing %s: %v", cache, err)
				continue
			}
			removed = append(removed, cache)
		case statErr == nil && info.IsDir():
			removed = append(removed, pruneNativeBuildCachesOfGoneCheckouts(ctx, cache, mirrored, logf)...)
		}
	}
	return removed
}
