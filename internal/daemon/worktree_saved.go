package daemon

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const savedCheckoutRefPrefix = "refs/attn/worktrees/"

type keptCheckoutError struct {
	reason string
	kind   deleteWorktreeFailureKind
}

func (e *keptCheckoutError) Error() string { return e.reason }

func keptCheckout(format string, args ...any) *removalFailure {
	return &removalFailure{err: &keptCheckoutError{reason: fmt.Sprintf(format, args...), kind: deleteWorktreeFailureKept}}
}

// saveAndRemoveCheckout records the checkout in a saved generation, closes its sessions, and removes
// it only once the generation holds everything on disk. The branch, its commits and its stashes stay.
func (d *Daemon) saveAndRemoveCheckout(protection worktreeCleanupProtection, wt *store.Worktree, opts deleteWorktreeOptions) *removalFailure {
	switch {
	case len(d.ensurePluginRegistry().handlersForSurface(worktreeDeleteProviderSurface)) > 0:
		return keptCheckout("kept %s: a worktree provider is installed, and attn cannot yet keep a provider's checkout restorable", wt.Path)
	case strings.TrimSpace(wt.Branch) == "":
		return keptCheckout("kept %s: it is on no branch, so nothing could bring it back", wt.Path)
	}
	finished, failure := d.settleEarlierSaves(protection, wt)
	if failure != nil || finished {
		return failure
	}
	unsaved, err := gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (git.Unsaved, error) {
		return client.UnsavedFiles(ctx, wt.Path)
	})
	switch {
	case err != nil:
		return &removalFailure{err: fmt.Errorf("kept %s: reading what it holds failed: %w", wt.Path, err)}
	case unsaved.Changed > 0:
		return &removalFailure{err: &keptCheckoutError{reason: fmt.Sprintf("kept %s: it has unfinished changes; commit or stash them, then delete it", wt.Path), kind: deleteWorktreeFailureDirtyWorktree}}
	case len(unsaved.Ignored.Kept) > 0:
		return keptCheckout("kept %s: ignored %s may hold files no build recreates", wt.Path, keptIgnoredSummary(unsaved.Ignored.Kept))
	}
	plan, err := Call[protocol.WorktreeRemovalPlan](protection.Context(), d.router(), protocol.WorktreeRemovalPrepareMessage{
		Cmd: protocol.CmdWorktreeRemovalPrepare, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch,
	})
	if err != nil {
		return &removalFailure{err: fmt.Errorf("worktree %s was left in place: %w", wt.Path, err), unclassified: true}
	}
	generation := uuid.NewString()
	row := store.SavedCheckout{Generation: generation, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch, Ref: savedCheckoutRefPrefix + generation}
	if err := d.store.BeginSavingCheckout(row, time.Now()); err != nil {
		return &removalFailure{err: fmt.Errorf("kept %s: recording its saved generation failed: %w", wt.Path, err), unclassified: true}
	}
	crashpoint.At(pausepoint.SavedCheckoutBegun)
	saved, err := gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (git.SavedCheckout, error) {
		return client.SaveCheckout(ctx, wt.Path, row.Ref, "")
	})
	if err != nil {
		_ = d.store.ForgetSavedCheckout(generation)
		return &removalFailure{err: fmt.Errorf("kept %s: %w", wt.Path, err)}
	}
	row.Commit, row.Head, row.GitDir, row.Ignored = saved.Commit, saved.Head, saved.GitDir, saved.Ignored
	if err := d.store.RecordSavedCheckout(row, time.Now()); err != nil {
		d.releaseUnusedGeneration(protection.Context(), row, saved)
		return &removalFailure{err: fmt.Errorf("kept %s: recording its saved generation failed: %w", wt.Path, err), unclassified: true}
	}
	crashpoint.At(pausepoint.SavedCheckoutRecorded)
	if _, err := Call[struct{}](protection.Context(), d.router(), protocol.WorktreeRemovedMessage{Cmd: protocol.CmdWorktreeRemoved, Path: wt.Path}); err != nil {
		d.releaseUnusedGeneration(protection.Context(), row, saved)
		return &removalFailure{err: fmt.Errorf("kept %s: closing its sessions failed: %w", wt.Path, err), unclassified: true}
	}
	removeErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.RemoveSavedCheckout(ctx, saved)
	})
	var refusal *git.Refusal
	switch {
	case errors.As(removeErr, &refusal):
		d.releaseUnusedGeneration(protection.Context(), row, saved)
		return keptCheckout("kept %s: %v", wt.Path, removeErr)
	case removeErr != nil:
		_ = d.store.NoteSavedCheckoutFailure(generation, removeErr.Error(), time.Now())
		return &removalFailure{err: fmt.Errorf("removing %s stopped partway, and removing it again finishes: %w", wt.Path, removeErr), unclassified: true}
	}
	crashpoint.At(pausepoint.SavedCheckoutRemoved)
	if moved, err := d.store.MoveSavedCheckout(generation, store.SavedCheckoutSaving, store.SavedCheckoutSaved, "", time.Now()); err != nil || !moved {
		return &removalFailure{err: fmt.Errorf("worktree %s was removed, but recording its saved generation failed (moved %v): %v", wt.Path, moved, err), unclassified: true}
	}
	return d.finalizeDeletedWorktree(protection, wt, plan.Seeds, opts)
}

func keptIgnoredSummary(kept []string) string {
	const named = 3
	summary := strings.Join(kept[:min(len(kept), named)], ", ")
	if more := len(kept) - named; more > 0 {
		summary += fmt.Sprintf(" and %d more", more)
	}
	return summary
}

// settleEarlierSaves finishes a removal that stopped after its checkout left the path, and drops
// what an interrupted save left for a checkout that is still there.
func (d *Daemon) settleEarlierSaves(protection worktreeCleanupProtection, wt *store.Worktree) (bool, *removalFailure) {
	rows, err := d.savedCheckoutsAt(wt.MainRepo, wt.Path)
	if err != nil {
		return false, &removalFailure{err: fmt.Errorf("kept %s: reading its saved generations failed: %w", wt.Path, err), unclassified: true}
	}
	_, statErr := os.Lstat(wt.Path)
	for _, row := range rows {
		switch {
		case d.leftoverSaves.holds(row.Generation):
			return false, keptCheckout("kept %s: attn is still settling what the last daemon left of it; try again shortly", wt.Path)
		case row.Phase != store.SavedCheckoutSaving:
			return false, keptCheckout("kept %s: attn still holds saved work for it at %s", wt.Path, row.Ref)
		case row.Commit == "":
			if err := d.store.ForgetSavedCheckout(row.Generation); err != nil {
				return false, &removalFailure{err: err, unclassified: true}
			}
		case errors.Is(statErr, fs.ErrNotExist):
			return true, d.finishInterruptedRemoval(protection, wt, row)
		default:
			d.releaseUnusedGeneration(protection.Context(), row, gitSavedCheckout(row))
		}
	}
	return false, nil
}

func (d *Daemon) finishInterruptedRemoval(protection worktreeCleanupProtection, wt *store.Worktree, row store.SavedCheckout) *removalFailure {
	err := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.RemoveSavedCheckout(ctx, gitSavedCheckout(row))
	})
	if err != nil {
		return &removalFailure{err: fmt.Errorf("finishing the removal of %s failed: %w", wt.Path, err), unclassified: true}
	}
	if _, err := d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutSaving, store.SavedCheckoutSaved, "", time.Now()); err != nil {
		return &removalFailure{err: err, unclassified: true}
	}
	return d.finalizeDeletedWorktree(protection, wt, nil, deleteWorktreeOptions{RemovalAction: "deleted", RemovalReason: "finishing an interrupted removal"})
}

func (d *Daemon) savedCheckoutsAt(mainRepo, path string) ([]store.SavedCheckout, error) {
	rows, err := d.store.SavedCheckoutsFor(mainRepo, path, "")
	return slices.DeleteFunc(rows, func(row store.SavedCheckout) bool { return row.Path != path }), err
}

func (d *Daemon) releaseUnusedGeneration(ctx context.Context, row store.SavedCheckout, saved git.SavedCheckout) {
	err := d.gitExecution().Run(ctx, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.ReleaseSavedCheckout(ctx, row.MainRepo, saved)
	})
	if err != nil {
		d.logf("worktree %s: kept, but releasing its unused saved generation %s failed: %v", row.Path, row.Ref, err)
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, err.Error(), time.Now())
		return
	}
	if err := d.store.ForgetSavedCheckout(row.Generation); err != nil {
		d.logf("worktree %s: forgetting its unused saved generation %s: %v", row.Path, row.Ref, err)
	}
}

func gitSavedCheckout(row store.SavedCheckout) git.SavedCheckout {
	return git.SavedCheckout{Ref: row.Ref, Commit: row.Commit, Path: row.Path, GitDir: row.GitDir, Branch: row.Branch, Head: row.Head, Ignored: row.Ignored}
}

type savedReturn struct {
	row    *store.SavedCheckout
	refuse string
}

// savedReturnFor finds the saved generation that decides how the worktree at root on branch comes
// back. A generation saved at root or of branch takes precedence over recreating from the branch.
func (d *Daemon) savedReturnFor(repo, root, branch string) (savedReturn, error) {
	rows, err := d.store.SavedCheckoutsFor(repo, root, branch)
	if err != nil || len(rows) == 0 {
		return savedReturn{}, err
	}
	if len(rows) > 1 {
		return savedReturn{refuse: fmt.Sprintf("%d saved generations name %s or branch %s; recover them explicitly", len(rows), root, branch)}, nil
	}
	row := rows[0]
	switch {
	case row.Path != root:
		return savedReturn{refuse: fmt.Sprintf("branch %s was saved from %s, not %s", branch, row.Path, root)}, nil
	case row.Branch != branch:
		return savedReturn{refuse: fmt.Sprintf("%s was saved on branch %s, not %s", root, row.Branch, branch)}, nil
	case d.leftoverSaves.holds(row.Generation):
		return savedReturn{refuse: fmt.Sprintf("attn is still settling what the last daemon left of %s; try again shortly", root)}, nil
	case row.Phase == store.SavedCheckoutSaving:
		return savedReturn{refuse: fmt.Sprintf("removing %s did not finish; delete it again to finish saving it", root)}, nil
	case row.Phase == store.SavedCheckoutRestoring:
		return savedReturn{refuse: fmt.Sprintf("putting %s back stopped partway; check it and recover it explicitly from %s", root, row.Ref)}, nil
	}
	return savedReturn{row: &row}, nil
}

func (d *Daemon) checkSavedTip(ctx context.Context, row store.SavedCheckout) (string, error) {
	type tips struct{ branch, snapshot string }
	got, err := gitValue(ctx, d.gitExecution(), reopenGitTask, func(ctx context.Context, client *git.Client) (tips, error) {
		branch, err := client.ResolveCommit(ctx, row.MainRepo, "refs/heads/"+row.Branch)
		if err != nil {
			return tips{}, err
		}
		if held, err := client.RefExists(ctx, row.MainRepo, row.Ref); err != nil || !held {
			return tips{branch: branch}, err
		}
		snapshot, err := client.ResolveCommit(ctx, row.MainRepo, row.Ref)
		return tips{branch: branch, snapshot: snapshot}, err
	})
	switch {
	case err != nil:
		return "", err
	case got.snapshot != row.Commit:
		return fmt.Sprintf("the snapshot attn saved of %s at %s is missing, so it needs an explicit recovery", row.Path, row.Ref), nil
	case got.branch != row.Head:
		return fmt.Sprintf("branch %s moved from %s to %s since %s was saved; the saved work stays at %s for an explicit recovery",
			row.Branch, shortCommit(row.Head), shortCommit(got.branch), row.Path, row.Ref), nil
	}
	return "", nil
}

func shortCommit(commit string) string {
	if len(commit) > 12 {
		return commit[:12]
	}
	return commit
}

// restoreSavedCheckout puts a saved generation back at its path. Only one caller moves a generation
// into restoring; a refused restore returns it to saved, and any other failure leaves it restoring
// for an explicit recovery.
func (d *Daemon) restoreSavedCheckout(protection foregroundCleanupProtection, row store.SavedCheckout) error {
	saved := gitSavedCheckout(row)
	moved, err := d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutSaved, store.SavedCheckoutRestoring, "", time.Now())
	if err != nil {
		return err
	}
	if !moved {
		return fmt.Errorf("%s is already being put back", row.Path)
	}
	crashpoint.At(pausepoint.SavedCheckoutRestoring)
	restoreErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.RestoreSavedCheckout(ctx, row.MainRepo, saved)
	})
	var refusal *git.Refusal
	switch {
	case errors.As(restoreErr, &refusal):
		_, _ = d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutRestoring, store.SavedCheckoutSaved, restoreErr.Error(), time.Now())
		return fmt.Errorf("%s stays saved: %w", row.Path, restoreErr)
	case restoreErr != nil:
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, restoreErr.Error(), time.Now())
		return fmt.Errorf("putting %s back did not verify; it stays there for inspection and its saved work stays at %s: %w", row.Path, row.Ref, restoreErr)
	}
	crashpoint.At(pausepoint.SavedCheckoutRestored)
	d.finishRestore(protection, row)
	return nil
}

func (d *Daemon) finishRestore(protection foregroundCleanupProtection, row store.SavedCheckout) {
	releaseErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.ReleaseSavedCheckout(ctx, row.MainRepo, gitSavedCheckout(row))
	})
	if releaseErr != nil {
		d.logf("worktree %s: put back, but releasing %s failed: %v", row.Path, row.Ref, releaseErr)
	}
	if err := d.store.ForgetSavedCheckout(row.Generation); err != nil {
		d.logf("worktree %s: put back, but forgetting generation %s failed: %v", row.Path, row.Generation, err)
	}
	d.registerCreatedWorktree(protection, row.MainRepo, row.Path, row.Branch)
}

// leftoverSaves holds the generations a save or restore was still moving when the last daemon
// stopped. Only the startup settle acts on them; every other path refuses them until it is done.
type leftoverSaves struct {
	mu          sync.Mutex
	generations map[string]bool
}

func (l *leftoverSaves) holds(generation string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.generations[generation]
}

func (l *leftoverSaves) settled(generation string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	delete(l.generations, generation)
}

// claimLeftoverSaves runs before the daemon serves anything, so every row it finds was left by an
// earlier daemon.
func (d *Daemon) claimLeftoverSaves() []store.SavedCheckout {
	rows, err := d.store.UnsettledSavedCheckouts()
	if err != nil {
		d.logf("saved checkouts: reading the unsettled ones failed: %v", err)
		return nil
	}
	d.leftoverSaves.mu.Lock()
	defer d.leftoverSaves.mu.Unlock()
	d.leftoverSaves.generations = map[string]bool{}
	for _, row := range rows {
		d.leftoverSaves.generations[row.Generation] = true
	}
	return rows
}

// settleLeftoverSaves finishes or undoes every save and restore that stopped when the last daemon
// did, from what the path, its registration and the generation's ref show now. A put-back checkout
// that does not match its generation stays restoring for an explicit recovery.
func (d *Daemon) settleLeftoverSaves(rows []store.SavedCheckout) {
	defer pausepoint.At(pausepoint.SavedCheckoutsSettled)
	for _, row := range rows {
		err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
			return d.settleSavedCheckout(protection, row)
		})
		d.leftoverSaves.settled(row.Generation)
		if err != nil {
			d.logf("saved checkout %s at %s (%s): %v", row.Generation, row.Path, row.Phase, err)
		}
	}
}

func (d *Daemon) settleSavedCheckout(protection foregroundCleanupProtection, row store.SavedCheckout) error {
	_, statErr := os.Lstat(row.Path)
	missing := errors.Is(statErr, fs.ErrNotExist)
	switch {
	case row.Phase == store.SavedCheckoutSaving && row.Commit == "":
		return d.store.ForgetSavedCheckout(row.Generation)
	case row.Phase == store.SavedCheckoutSaving && missing:
		wt := d.store.GetWorktree(row.Path)
		if wt == nil {
			wt = &store.Worktree{Path: row.Path, MainRepo: row.MainRepo, Branch: row.Branch}
		}
		if failure := d.finishInterruptedRemoval(protection, wt, row); failure != nil {
			return failure.err
		}
		return nil
	case row.Phase == store.SavedCheckoutSaving:
		d.releaseUnusedGeneration(protection.Context(), row, gitSavedCheckout(row))
		return nil
	case missing:
		_, err := d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutRestoring, store.SavedCheckoutSaved, "", time.Now())
		return err
	}
	matchErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.MatchesSavedCheckout(ctx, row.MainRepo, gitSavedCheckout(row))
	})
	if matchErr != nil {
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, matchErr.Error(), time.Now())
		return fmt.Errorf("left for an explicit recovery: %w", matchErr)
	}
	d.finishRestore(protection, row)
	return nil
}
