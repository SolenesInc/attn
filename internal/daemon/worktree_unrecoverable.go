package daemon

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/store"
)

// rebuildablePaths reads what the repository declares its tools make again from the branch its
// work merges into, so the declaration also covers worktrees older than it.
func (d *Daemon) rebuildablePaths(ctx context.Context, lane gitLane, repo string) (git.Rebuildable, error) {
	stored := d.storedIntegrationBranch(repo)
	declared, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: lane}, func(runCtx context.Context, client *git.Client) (git.Rebuildable, error) {
		branch := strings.TrimPrefix(stored, "origin/")
		if branch == "" {
			branch, _ = client.GetDefaultBranch(runCtx, repo)
			if cause := context.Cause(runCtx); cause != nil {
				return nil, cause
			}
		}
		if branch == "" {
			branch = "main"
		}
		for _, ref := range []string{"refs/remotes/origin/" + branch, "refs/heads/" + branch} {
			exists, err := client.RefExists(runCtx, repo, ref)
			if err != nil {
				return nil, err
			}
			if exists {
				return client.RebuildableAt(runCtx, repo, ref)
			}
		}
		return nil, nil
	})
	if err != nil {
		return nil, fmt.Errorf("reading what %s declares rebuildable failed: %w", repo, err)
	}
	return declared, nil
}

// unrecoverableIn says what removing the worktree would lose for good, or "" when nothing.
func (d *Daemon) unrecoverableIn(ctx context.Context, lane gitLane, wt *store.Worktree, ignored []string, vouched []git.Vouched, rebuildable git.Rebuildable) (string, error) {
	if kept := git.SortIgnored(wt.Path, ignored, vouched, rebuildable).Kept; len(kept) > 0 {
		return fmt.Sprintf("ignored %s may hold files no build or plugin recreates", keptIgnoredSummary(kept)), nil
	}
	nested, err := d.checkoutsInside(ctx, lane, wt)
	if err != nil {
		return "", fmt.Errorf("listing the checkouts inside it failed: %w", err)
	}
	for _, state := range nested {
		within, err := filepath.Rel(localMachine().canonicalize(wt.Path).path, state.Path)
		if err != nil {
			return "", err
		}
		row := d.store.GetWorktree(state.Path)
		switch {
		case state.Locked:
			return fmt.Sprintf("git reports the worktree %s inside it locked", within), nil
		case row != nil && row.Pinned():
			return fmt.Sprintf("the worktree %s inside it is kept forever by you", within), nil
		case !rebuildable.Covers(filepath.ToSlash(within)):
			return fmt.Sprintf("%s inside it is a worktree of its own; remove that one first", within), nil
		}
		onBranch, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: lane}, func(runCtx context.Context, client *git.Client) (bool, error) {
			return client.OnSomeBranch(runCtx, wt.MainRepo, state.HeadSHA)
		})
		if err != nil {
			return "", err
		}
		if !onBranch {
			return fmt.Sprintf("the worktree %s inside it holds commits that are on no branch", within), nil
		}
	}
	return "", nil
}

func (d *Daemon) checkoutsInside(ctx context.Context, lane gitLane, wt *store.Worktree) ([]git.WorktreeState, error) {
	states, err := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: lane}, func(runCtx context.Context, client *git.Client) ([]git.WorktreeState, error) {
		return client.ListWorktreeStates(runCtx, wt.MainRepo)
	})
	if err != nil {
		return nil, err
	}
	root := localMachine().normalize(wt.Path)
	var inside []git.WorktreeState
	for _, state := range states {
		path := localMachine().normalize(state.Path)
		if path.AtOrBelow(root) && !path.Equal(root) {
			inside = append(inside, state)
		}
	}
	return inside, nil
}

func (d *Daemon) forgetCheckoutsRemovedWith(ctx context.Context, wt *store.Worktree, lease *checkoutLease) {
	if _, err := os.Stat(wt.MainRepo); errors.Is(err, fs.ErrNotExist) {
		return
	}
	ctx = context.WithoutCancel(ctx)
	inside, err := d.checkoutsInside(ctx, gitInteractive, wt)
	if err != nil {
		d.logf("worktree %s: listing the checkouts that went with it: %v", wt.Path, err)
		return
	}
	for _, state := range inside {
		err := d.runCheckoutMutation(ctx, lease, checkoutKey{path: wt.Path, mainRepo: wt.MainRepo, branch: wt.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			return client.ForgetMissingWorktree(ctx, wt.MainRepo, state.Path)
		})
		if err != nil {
			d.logf("worktree %s: forgetting the checkout %s that went with it: %v", wt.Path, state.Path, err)
			continue
		}
		d.store.RemoveWorktree(state.Path, busFact(FactWorktreeDeleted, state.Path))
	}
}
