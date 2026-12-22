package daemon

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const savedCheckoutRefPrefix = "refs/attn/worktrees/"

type keptCheckoutError struct {
	path    string
	why     string
	kind    deleteWorktreeFailureKind
	unsaved *git.ChangedWork
}

func (e *keptCheckoutError) Error() string { return "kept " + e.path + ": " + e.why }

func (e *keptCheckoutError) sweepStatus() store.WorktreeSweepStatus {
	if e.kind == deleteWorktreeFailureDirtyWorktree {
		return store.WorktreeSweepKeptDirty
	}
	return store.WorktreeSweepKeptUnsaveable
}

func keptCheckout(path, format string, args ...any) *removalFailure {
	return &removalFailure{err: &keptCheckoutError{path: path, why: fmt.Sprintf(format, args...), kind: deleteWorktreeFailureKept}}
}

func (d *Daemon) saveAndRemoveCheckout(protection worktreeCleanupProtection, wt *store.Worktree, opts deleteWorktreeOptions, lease *checkoutLease) *removalFailure {
	type onDisk struct {
		git.Unsaved
		tip, branch string
	}
	var unsaved onDisk
	for {
		finished, waited, failure := d.settleEarlierSaves(protection, wt, lease)
		if failure != nil || finished {
			return failure
		}
		if waited {
			if d.enrollmentStatus().IsHome() {
				own, others := d.sessionsWorkingIn("", wt.Path, opts.Requester)
				if others || len(own) > 0 && !opts.CloseSessions {
					kind, why := worktreeInUse(opts.Requester, own, others)
					return &removalFailure{err: &keptCheckoutError{path: wt.Path, why: why, kind: kind}}
				}
			}
			continue
		}
		if _, statErr := os.Lstat(wt.Path); errors.Is(statErr, fs.ErrNotExist) {
			return d.forgetMissingWorktree(protection, wt, opts, lease)
		}
		var err error
		unsaved, err = gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (onDisk, error) {
			held, err := client.UnsavedFiles(ctx, wt.Path)
			if err != nil {
				return onDisk{}, err
			}
			tip, err := client.GetHeadCommit(ctx, wt.Path)
			if err != nil {
				return onDisk{}, err
			}
			branch, err := client.CheckedOutBranch(ctx, wt.Path)
			return onDisk{Unsaved: held, tip: tip, branch: branch}, err
		})
		switch {
		case err != nil:
			return &removalFailure{err: fmt.Errorf("kept %s: reading what it holds failed: %w", wt.Path, err)}
		case unsaved.branch == "":
			return keptCheckout(wt.Path, "it is on no branch, so nothing could bring it back")
		}
		wt.Branch = unsaved.branch
		waited, expandErr := lease.expand(protection.Context(), checkoutKey{path: wt.Path, mainRepo: wt.MainRepo, branch: wt.Branch})
		if expandErr != nil {
			return &removalFailure{err: fmt.Errorf("kept %s: %w", wt.Path, expandErr)}
		}
		if waited {
			if d.enrollmentStatus().IsHome() {
				own, others := d.sessionsWorkingIn("", wt.Path, opts.Requester)
				if others || len(own) > 0 && !opts.CloseSessions {
					kind, why := worktreeInUse(opts.Requester, own, others)
					return &removalFailure{err: &keptCheckoutError{path: wt.Path, why: why, kind: kind}}
				}
			}
			continue
		}
		break
	}
	approved := opts.SaveChanges
	if unsaved.Changed > 0 {
		admitted, failure := d.admitUnfinishedChanges(protection, wt, approved, opts.SaveUnfinished)
		if failure != nil {
			return failure
		}
		approved = admitted
		ignored, err := gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (git.IgnoredEntries, error) {
			return client.IgnoredEntries(ctx, wt.Path)
		})
		if err != nil {
			return &removalFailure{err: fmt.Errorf("kept %s: reading what it holds failed: %w", wt.Path, err)}
		}
		unsaved.Ignored = ignored
	}
	plugins := d.setupPluginsOf(wt)
	setup, failure := d.captureWorktreeSetup(protection.Context(), wt, plugins, unsaved.tip)
	if failure != nil {
		return failure
	}
	vouched := vouchedEntries(setup)
	rebuildable, err := d.rebuildablePaths(protection.Context(), gitInteractive, wt.MainRepo)
	if err != nil {
		return &removalFailure{err: fmt.Errorf("kept %s: %w", wt.Path, err)}
	}
	why, err := d.unrecoverableIn(protection.Context(), gitInteractive, wt, unsaved.Ignored.Kept, vouched, rebuildable)
	if err != nil {
		return &removalFailure{err: fmt.Errorf("kept %s: %w", wt.Path, err)}
	}
	if why != "" {
		return keptCheckout(wt.Path, "%s", why)
	}
	plan, err := Call[protocol.WorktreeRemovalPlan](protection.Context(), d.router(), protocol.WorktreeRemovalPrepareMessage{
		Cmd: protocol.CmdWorktreeRemovalPrepare, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch,
	})
	if err != nil {
		return &removalFailure{err: fmt.Errorf("worktree %s was left in place: %w", wt.Path, err), unclassified: true}
	}
	if failure := d.clearWorktreeOfProcesses(protection, wt.Path, opts.CloseSessions, lease); failure != nil {
		return failure
	}
	owner, err := d.worktreeAccessFor(protection.Context(), opts.Requester).owner(wt.Path)
	if err != nil {
		return &removalFailure{err: fmt.Errorf("kept %s: reading which profiles worked in it failed: %w", wt.Path, err), unclassified: true}
	}
	generation := uuid.NewString()
	row := store.SavedCheckout{Generation: generation, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch, Ref: savedCheckoutRefPrefix + generation, Plugins: plugins, Setup: setup, Owner: owner}
	if err := d.store.BeginSavingCheckout(row, d.clock.Wall()); err != nil {
		return &removalFailure{err: fmt.Errorf("kept %s: recording its saved generation failed: %w", wt.Path, err), unclassified: true}
	}
	crashpoint.At(pausepoint.SavedCheckoutBegun)
	pausepoint.At(pausepoint.SavedCheckoutBegun)
	saved, err := checkoutMutationValue(protection.Context(), d, lease, checkoutKey{path: wt.Path, mainRepo: wt.MainRepo, branch: wt.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (git.SavedCheckout, error) {
		return client.SaveCheckout(ctx, wt.Path, row.Ref, "")
	})
	saved.Vouched, saved.Rebuildable = vouched, rebuildable
	if err != nil {
		_ = d.store.ForgetSavedCheckout(generation)
		var unsaveable *git.Refusal
		if errors.As(err, &unsaveable) {
			return keptCheckout(wt.Path, "%v", err)
		}
		return &removalFailure{err: fmt.Errorf("kept %s: %w", wt.Path, err)}
	}
	if saved.Branch != row.Branch {
		d.releaseUnusedGeneration(protection.Context(), row, saved, lease)
		return keptCheckout(wt.Path, "it left branch %s while attn was saving it; delete it again", row.Branch)
	}
	if failure := d.verifyCapturedChanges(protection, wt, row, saved, approved, opts.SaveUnfinished, lease); failure != nil {
		return failure
	}
	row.Commit, row.Head, row.GitDir, row.Ignored = saved.Commit, saved.Head, saved.GitDir, saved.Ignored
	if err := d.store.RecordSavedCheckout(row, d.clock.Wall()); err != nil {
		d.releaseUnusedGeneration(protection.Context(), row, saved, lease)
		return &removalFailure{err: fmt.Errorf("kept %s: recording its saved generation failed: %w", wt.Path, err), unclassified: true}
	}
	crashpoint.At(pausepoint.SavedCheckoutRecorded)
	pausepoint.At(pausepoint.SavedCheckoutRecorded)
	removeErr := d.runCheckoutMutation(protection.Context(), lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.RemoveSavedCheckout(ctx, saved)
	})
	var refusal *git.Refusal
	switch {
	case errors.As(removeErr, &refusal):
		d.releaseUnusedGeneration(protection.Context(), row, saved, lease)
		return keptCheckout(wt.Path, "%v", removeErr)
	case removeErr != nil:
		_ = d.store.NoteSavedCheckoutFailure(generation, removeErr.Error(), d.clock.Wall())
		return &removalFailure{err: fmt.Errorf("removing %s stopped partway, and removing it again finishes: %w", wt.Path, removeErr), unclassified: true}
	}
	crashpoint.At(pausepoint.SavedCheckoutRemoved)
	if err := d.markCheckoutRemoved(row); err != nil {
		return &removalFailure{err: fmt.Errorf("worktree %s was removed, but recording its saved generation failed: %w", wt.Path, err), unclassified: true}
	}
	return d.finalizeDeletedWorktree(protection, wt, plan.Seeds, opts, lease)
}

func (d *Daemon) forgetMissingWorktree(protection worktreeCleanupProtection, wt *store.Worktree, opts deleteWorktreeOptions, lease *checkoutLease) *removalFailure {
	if _, repoErr := os.Stat(wt.MainRepo); !errors.Is(repoErr, fs.ErrNotExist) {
		err := d.runCheckoutMutation(protection.Context(), lease, checkoutKey{path: wt.Path}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			entries, err := client.ObserveWorktrees(ctx, wt.MainRepo)
			if err != nil {
				return err
			}
			if !slices.ContainsFunc(entries, func(e git.WorktreeEntry) bool { return e.Path == wt.Path }) {
				return nil
			}
			return client.ForgetMissingWorktree(ctx, wt.MainRepo, wt.Path)
		})
		if err != nil {
			return &removalFailure{err: fmt.Errorf("dropping missing worktree %s failed: %w", wt.Path, err)}
		}
	}
	plan, err := Call[protocol.WorktreeRemovalPlan](protection.Context(), d.router(), protocol.WorktreeRemovalPrepareMessage{
		Cmd: protocol.CmdWorktreeRemovalPrepare, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch,
	})
	if err != nil {
		return &removalFailure{err: fmt.Errorf("dropping missing worktree %s: %w", wt.Path, err), unclassified: true}
	}
	return d.finalizeDeletedWorktree(protection, wt, plan.Seeds, opts, lease)
}

func (d *Daemon) verifyCapturedChanges(protection worktreeCleanupProtection, wt *store.Worktree, row store.SavedCheckout, saved git.SavedCheckout, approved string, saveUnfinished bool, lease *checkoutLease) *removalFailure {
	if approved == "" {
		held, err := gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (git.Unsaved, error) {
			return client.UnsavedFiles(ctx, wt.Path)
		})
		if err != nil {
			d.releaseUnusedGeneration(protection.Context(), row, saved, lease)
			return &removalFailure{err: fmt.Errorf("kept %s: verifying its saved snapshot failed: %w", wt.Path, err)}
		}
		if held.Changed == 0 {
			return nil
		}
		d.releaseUnusedGeneration(protection.Context(), row, saved, lease)
		if _, failure := d.admitUnfinishedChanges(protection, wt, "", saveUnfinished); failure != nil {
			var kept *keptCheckoutError
			if errors.As(failure.err, &kept) && kept.unsaved != nil && len(kept.unsaved.Files) == 0 {
				return &removalFailure{err: &keptCheckoutError{path: wt.Path, why: "it changed while attn was saving it; delete it again", kind: deleteWorktreeFailureDirtyWorktree}}
			}
			return failure
		}
		return &removalFailure{err: &keptCheckoutError{path: wt.Path, why: "it changed while attn was saving it; delete it again", kind: deleteWorktreeFailureDirtyWorktree}}
	}
	if _, failure := d.admitUnfinishedChanges(protection, wt, approved, saveUnfinished); failure != nil {
		d.releaseUnusedGeneration(protection.Context(), row, saved, lease)
		return failure
	}
	return nil
}

func (d *Daemon) admitUnfinishedChanges(protection worktreeCleanupProtection, wt *store.Worktree, approved string, saveUnfinished bool) (string, *removalFailure) {
	dirty := func(why string, work *git.ChangedWork) *removalFailure {
		return &removalFailure{err: &keptCheckoutError{path: wt.Path, why: why, kind: deleteWorktreeFailureDirtyWorktree, unsaved: work}}
	}
	_, automatic := protection.(automaticWorktreeCleanupProtection)
	if automatic && !saveUnfinished {
		return "", dirty("it has unfinished changes; commit or stash them, then delete it", nil)
	}
	work, err := gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (git.ChangedWork, error) {
		return client.ChangedWork(ctx, wt.Path)
	})
	if err != nil {
		return "", &removalFailure{err: fmt.Errorf("kept %s: reading its unfinished changes failed: %w", wt.Path, err)}
	}
	switch {
	case automatic && approved == "":
		vitals, vitalsErr := d.vitals.Read(protection.Context(), []string{wt.Path}, true)
		volumeOf, volumes := worktreeVolumes(vitals.Disks, vitalsErr == nil)
		if why := unfinishedChangesOverflow(work, volumes[volumeOf[wt.Path]]); why != "" {
			return "", dirty(why, nil)
		}
		return work.Token, nil
	case automatic && approved != work.Token:
		return "", dirty("its unfinished changes changed while attn was saving it; the next pass decides again", nil)
	case approved == "":
		files := fmt.Sprintf("%d files", len(work.Files))
		if len(work.Files) == 1 {
			files = "1 file"
		}
		return "", dirty(fmt.Sprintf("it has unfinished changes in %s; commit or stash them, or save them to local Git with the delete", files), &work)
	case approved != work.Token:
		return "", dirty("its unfinished changes are not the ones you approved; review them again", &work)
	}
	return approved, nil
}

func (d *Daemon) clearWorktreeOfProcesses(protection worktreeCleanupProtection, path string, closingSessions bool, lease *checkoutLease) *removalFailure {
	refuseWorkers := !closingSessions
	local := localMachine()
	processes, err := localProcessPaths(local)
	if err != nil {
		if refuseWorkers {
			return keptCheckout(path, "the processes working in it could not be read: %v", err)
		}
		return nil
	}
	root := local.normalize(path)
	watched := false
	for _, process := range processes {
		switch {
		case !process.worksInside(root):
		case process.gitFileWatcher:
			watched = true
		case refuseWorkers:
			return keptCheckout(path, "%s (pid %d) works inside it; stop it first", process.Name, process.PID)
		}
	}
	if !watched {
		return nil
	}
	err = d.runCheckoutMutation(protection.Context(), lease, checkoutKey{path: path}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.StopFileWatcher(ctx, path)
	})
	if err != nil {
		return keptCheckout(path, "stopping git's file watcher in it failed: %v", err)
	}
	return nil
}

func keptIgnoredSummary(kept []string) string {
	const named = 3
	summary := strings.Join(kept[:min(len(kept), named)], ", ")
	if more := len(kept) - named; more > 0 {
		summary += fmt.Sprintf(" and %d more", more)
	}
	return summary
}

func (d *Daemon) settleEarlierSaves(protection worktreeCleanupProtection, wt *store.Worktree, lease *checkoutLease) (bool, bool, *removalFailure) {
	rows, err := d.savedCheckoutsAt(wt.MainRepo, wt.Path)
	if err != nil {
		return false, false, &removalFailure{err: fmt.Errorf("kept %s: reading its saved generations failed: %w", wt.Path, err), unclassified: true}
	}
	_, statErr := os.Lstat(wt.Path)
	held := ""
	for _, row := range rows {
		switch {
		case d.checkoutCoord.holdsLeftover(row.Generation):
			return false, false, keptCheckout(wt.Path, "attn is still settling what the last daemon left of it; try again shortly")
		case row.Phase != store.SavedCheckoutSaving:
			held = row.Ref
		default:
			waited, expandErr := lease.expand(protection.Context(), checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch})
			if expandErr != nil {
				return false, false, &removalFailure{err: fmt.Errorf("kept %s: %w", wt.Path, expandErr)}
			}
			if waited {
				return false, true, nil
			}
			switch {
			case row.Commit == "":
				if err := d.forgetUnrecordedSave(protection.Context(), row, lease); err != nil {
					return false, false, &removalFailure{err: err, unclassified: true}
				}
			case errors.Is(statErr, fs.ErrNotExist):
				return true, false, d.finishInterruptedRemoval(protection, wt, row, lease)
			default:
				d.releaseUnusedGeneration(protection.Context(), row, gitSavedCheckout(row), lease)
			}
		}
	}
	if held != "" && errors.Is(statErr, fs.ErrNotExist) {
		return false, false, keptCheckout(wt.Path, "attn still holds saved work for it at %s", held)
	}
	return false, false, nil
}

func (d *Daemon) markCheckoutRemoved(row store.SavedCheckout) error {
	superseded, err := d.store.MarkSavedCheckoutRemoved(row.Generation, d.clock.Wall())
	for _, ref := range superseded {
		d.logf("worktree %s: a newer save of branch %s supersedes %s, which stays in the repository", row.Path, row.Branch, ref)
	}
	return err
}

type unfinishedCheckoutError struct{ why string }

func (e *unfinishedCheckoutError) Error() string { return e.why }

func (d *Daemon) requireRestoredCheckout(wt *store.Worktree) error {
	rows, err := d.savedCheckoutsAt(wt.MainRepo, wt.Path)
	if err != nil {
		return fmt.Errorf("read the saved checkouts of %s: %w", wt.Path, err)
	}
	if slices.ContainsFunc(rows, func(row store.SavedCheckout) bool { return row.Phase == store.SavedCheckoutRestoring }) {
		return keptCheckout(wt.Path, "putting it back stopped partway, so it is yours to delete").err
	}
	return nil
}

func (d *Daemon) requireFinishedCheckout(path string) error {
	return d.checkFinishedCheckout(path, true)
}

func (d *Daemon) requireFinishedCheckoutClaimed(path string) error {
	return d.checkFinishedCheckout(path, false)
}

func (d *Daemon) checkFinishedCheckout(path string, allowInFlight bool) error {
	cwd := localMachine().canonicalize(path).path
	if allowInFlight {
		key := d.sharedCheckoutKey(context.Background(), cwd)
		if root := d.checkoutCoord.coveringRemoving(key); root != "" {
			return &unfinishedCheckoutError{fmt.Sprintf("removing %s has not finished; if no delete is still running, delete the worktree again to finish it", root)}
		}
		if _, root := d.checkoutCoord.coveringSettling(key); root != "" {
			return &unfinishedCheckoutError{fmt.Sprintf("attn is still settling what the last daemon left of %s; try again shortly", root)}
		}
	}
	rows, err := d.store.UnsettledSavedCheckouts()
	if err != nil {
		return fmt.Errorf("read unfinished saved checkouts: %w", err)
	}
	for _, row := range rows {
		within, err := filepath.Rel(localMachine().canonicalize(row.Path).path, cwd)
		if err != nil || !filepath.IsLocal(within) {
			continue
		}
		if d.checkoutCoord.holdsLeftover(row.Generation) {
			return &unfinishedCheckoutError{fmt.Sprintf("attn is still settling what the last daemon left of %s; try again shortly", row.Path)}
		}
		if _, err := os.Lstat(row.Path); errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if allowInFlight && row.Phase == store.SavedCheckoutRestoring && d.checkoutCoord.coveringRestore(row.Path) != nil {
			continue
		}
		if row.Phase == store.SavedCheckoutRestoring {
			return &unfinishedCheckoutError{fmt.Sprintf("putting %s back stopped partway: free it and branch %s, then run attn worktree restore %s, or keep what is there with attn worktree discard %s; its saved work is at %s", row.Path, row.Branch, row.Path, row.Path, row.Ref)}
		}
		return &unfinishedCheckoutError{fmt.Sprintf("removing %s has not finished; if no delete is still running, delete the worktree again to finish it", row.Path)}
	}
	return nil
}

func (d *Daemon) finishInterruptedRemoval(protection worktreeCleanupProtection, wt *store.Worktree, row store.SavedCheckout, lease *checkoutLease) *removalFailure {
	rebuildable, err := d.rebuildablePaths(protection.Context(), gitInteractive, row.MainRepo)
	if err != nil {
		return &removalFailure{err: fmt.Errorf("finishing the removal of %s failed: %w", wt.Path, err), unclassified: true}
	}
	saved := gitSavedCheckout(row)
	saved.Rebuildable = rebuildable
	err = d.runCheckoutMutation(protection.Context(), lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.RemoveSavedCheckout(ctx, saved)
	})
	var refusal *git.Refusal
	if errors.As(err, &refusal) {
		d.releaseUnusedGeneration(protection.Context(), row, saved, lease)
		return keptCheckout(wt.Path, "%v", err)
	}
	if err != nil {
		return &removalFailure{err: fmt.Errorf("finishing the removal of %s failed: %w", wt.Path, err), unclassified: true}
	}
	if err := d.markCheckoutRemoved(row); err != nil {
		return &removalFailure{err: err, unclassified: true}
	}
	d.checkoutCoord.leftoverSettled(row.Generation)
	plan, err := Call[protocol.WorktreeRemovalPlan](protection.Context(), d.router(), protocol.WorktreeRemovalPrepareMessage{
		Cmd: protocol.CmdWorktreeRemovalPrepare, MainRepo: wt.MainRepo, Path: wt.Path, Branch: wt.Branch,
	})
	if err != nil {
		d.logf("worktree %s: finishing its removal without noting its seeds: %v", wt.Path, err)
	}
	return d.finalizeDeletedWorktree(protection, wt, plan.Seeds, interruptedRemoval, lease)
}

func (d *Daemon) forgetUnrecordedSave(ctx context.Context, row store.SavedCheckout, lease *checkoutLease) error {
	ctx = context.WithoutCancel(ctx)
	if row.Ref != "" {
		if _, statErr := os.Stat(row.MainRepo); !errors.Is(statErr, fs.ErrNotExist) {
			err := d.runCheckoutMutation(ctx, lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
				current, err := client.SavedRefCommit(ctx, row.MainRepo, row.Ref)
				if err != nil || current == "" {
					return err
				}
				return client.ReleaseSavedCheckout(ctx, row.MainRepo, git.SavedCheckout{Ref: row.Ref, Commit: current})
			})
			if err != nil {
				return err
			}
		}
	}
	return d.store.ForgetSavedCheckout(row.Generation)
}

var interruptedRemoval = deleteWorktreeOptions{RemovalAction: "deleted", RemovalReason: "finishing an interrupted removal"}

func (d *Daemon) savedCheckoutsAt(mainRepo, path string) ([]store.SavedCheckout, error) {
	rows, err := d.store.SavedCheckoutsFor(mainRepo, path, "")
	return slices.DeleteFunc(rows, func(row store.SavedCheckout) bool { return row.Path != path }), err
}

func (d *Daemon) releaseUnusedGeneration(ctx context.Context, row store.SavedCheckout, saved git.SavedCheckout, lease *checkoutLease) {
	ctx = context.WithoutCancel(ctx)
	err := d.runCheckoutMutation(ctx, lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.ReleaseSavedCheckout(ctx, row.MainRepo, saved)
	})
	if err != nil {
		d.logf("worktree %s: kept, but releasing its unused saved generation %s failed: %v", row.Path, row.Ref, err)
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, err.Error(), d.clock.Wall())
		return
	}
	if err := d.store.ForgetSavedCheckout(row.Generation); err != nil {
		d.logf("worktree %s: forgetting its unused saved generation %s: %v", row.Path, row.Ref, err)
	}
}

func gitSavedCheckout(row store.SavedCheckout) git.SavedCheckout {
	return git.SavedCheckout{Ref: row.Ref, Commit: row.Commit, Path: row.Path, GitDir: row.GitDir, Branch: row.Branch, Head: row.Head, Ignored: row.Ignored, Vouched: vouchedEntries(row.Setup)}
}

type savedReturn struct {
	row     *store.SavedCheckout
	refuse  string
	pending string
}

func (d *Daemon) savedReturnFor(repo, root, branch string) (savedReturn, error) {
	return d.savedReturn(repo, root, branch, true)
}

func (d *Daemon) savedReturnForClaimed(repo, root, branch string) (savedReturn, error) {
	return d.savedReturn(repo, root, branch, false)
}

func (d *Daemon) prepareRestorePathClaimed(path string) (pending, conflict string, err error) {
	rows, err := d.savedCheckoutsAt("", path)
	if err != nil {
		return "", "", fmt.Errorf("reading the saved worktrees at %s failed: %w", path, err)
	}
	for _, other := range rows {
		switch {
		case d.checkoutCoord.holdsLeftover(other.Generation):
			return fmt.Sprintf("attn is still settling what the last daemon left of %s; try again shortly", path), "", nil
		case other.Phase == store.SavedCheckoutSaving:
			return "", fmt.Sprintf("removing %s did not finish; delete it again to finish saving it", path), nil
		}
	}
	if checkout.Local(path).Missing() {
		for _, other := range rows {
			if other.Phase != store.SavedCheckoutRestoring {
				continue
			}
			if _, err := d.store.MoveSavedCheckout(other.Generation, store.SavedCheckoutRestoring, store.SavedCheckoutSaved, "", d.clock.Wall()); err != nil {
				return "", "", fmt.Errorf("recording %s as saved again failed: %w", path, err)
			}
		}
	}
	return "", "", nil
}

func (d *Daemon) savedReturnOfClaimed(chosen store.SavedCheckout, exactGeneration bool) (savedReturn, error) {
	if !exactGeneration {
		return d.savedReturnForClaimed(chosen.MainRepo, chosen.Path, chosen.Branch)
	}
	rows, err := d.savedCheckoutsAt(chosen.MainRepo, chosen.Path)
	if err != nil {
		return savedReturn{}, err
	}
	row, found := savedGeneration(rows, chosen.Generation)
	if !found {
		return savedReturn{}, nil
	}
	return d.savedReturnOf(row, chosen.Path, chosen.Branch, false), nil
}

func (d *Daemon) savedReturn(repo, root, branch string, allowInFlightRestore bool) (savedReturn, error) {
	rows, err := d.store.SavedCheckoutsFor(repo, root, branch)
	if err != nil || len(rows) == 0 {
		return savedReturn{}, err
	}
	for _, other := range rows {
		if other.Path != root {
			continue
		}
		switch {
		case d.checkoutCoord.holdsLeftover(other.Generation):
			return savedReturn{pending: fmt.Sprintf("attn is still settling what the last daemon left of %s; try again shortly", root)}, nil
		case other.Phase == store.SavedCheckoutSaving:
			return savedReturn{refuse: fmt.Sprintf("removing %s did not finish; delete it again to finish saving it", root)}, nil
		}
	}
	exact := slices.DeleteFunc(slices.Clone(rows), func(row store.SavedCheckout) bool { return row.Path != root || row.Branch != branch })
	if len(exact) > 0 {
		rows = exact[len(exact)-1:]
	}
	if len(rows) > 1 {
		return savedReturn{refuse: fmt.Sprintf("%d saved generations name %s or branch %s; reopen the session of the one to keep", len(rows), root, branch)}, nil
	}
	return d.savedReturnOf(rows[0], root, branch, allowInFlightRestore), nil
}

func (d *Daemon) savedReturnOf(row store.SavedCheckout, root, branch string, allowInFlightRestore bool) savedReturn {
	switch {
	case row.Path != root:
		return savedReturn{refuse: fmt.Sprintf("branch %s was saved from %s, not %s", branch, row.Path, root)}
	case row.Branch != branch:
		return savedReturn{refuse: fmt.Sprintf("%s was saved on branch %s, not %s", root, row.Branch, branch)}
	case d.checkoutCoord.holdsLeftover(row.Generation):
		return savedReturn{pending: fmt.Sprintf("attn is still settling what the last daemon left of %s; try again shortly", root)}
	case row.Phase == store.SavedCheckoutSaving:
		return savedReturn{refuse: fmt.Sprintf("removing %s did not finish; delete it again to finish saving it", root)}
	case allowInFlightRestore && row.Phase == store.SavedCheckoutRestoring && d.checkoutCoord.coveringRestore(row.Path) != nil:
		return savedReturn{pending: fmt.Sprintf("attn is putting %s back now", root)}
	case row.Phase == store.SavedCheckoutRestoring:
		return savedReturn{refuse: fmt.Sprintf("putting %s back stopped partway: free it and branch %s, then run attn worktree restore %s, or keep what is there with attn worktree discard %s", root, row.Branch, root, root)}
	}
	return savedReturn{row: &row}
}

func (d *Daemon) checkSavedTip(ctx context.Context, row store.SavedCheckout) (string, error) {
	type tips struct{ branch, snapshot string }
	got, err := gitValue(ctx, d.gitExecution(), reopenGitTask, func(ctx context.Context, client *git.Client) (tips, error) {
		branch, err := client.ResolveCommit(ctx, row.MainRepo, "refs/heads/"+row.Branch)
		if err != nil {
			return tips{}, err
		}
		snapshot, err := client.SavedRefCommit(ctx, row.MainRepo, row.Ref)
		return tips{branch: branch, snapshot: snapshot}, err
	})
	switch {
	case err != nil:
		return "", err
	case got.snapshot != row.Commit:
		return fmt.Sprintf("the snapshot attn saved of %s at %s is missing; attn worktree discard %s forgets it", row.Path, row.Ref, row.Path), nil
	case got.branch != row.Head:
		return fmt.Sprintf("branch %s moved from %s to %s since %s was saved; the saved work stays at %s until attn worktree discard %s drops it",
			row.Branch, shortCommit(row.Head), shortCommit(got.branch), row.Path, row.Ref, row.Path), nil
	}
	return "", nil
}

func shortCommit(commit string) string {
	if len(commit) > 12 {
		return commit[:12]
	}
	return commit
}

func (d *Daemon) restoreSavedCheckout(protection foregroundCleanupProtection, row store.SavedCheckout, lease *checkoutLease) error {
	saved := gitSavedCheckout(row)
	moved, err := d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutSaved, store.SavedCheckoutRestoring, "", d.clock.Wall())
	if err != nil {
		return err
	}
	if !moved {
		return fmt.Errorf("%s is already being put back", row.Path)
	}
	mutateCtx := context.WithoutCancel(protection.Context())
	crashpoint.At(pausepoint.SavedCheckoutRestoring)
	pausepoint.At(pausepoint.SavedCheckoutPuttingBack)
	restoreErr := d.runCheckoutMutation(mutateCtx, lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.RestoreSavedCheckout(ctx, row.MainRepo, saved)
	})
	var refusal *git.Refusal
	switch {
	case errors.As(restoreErr, &refusal):
		_, _ = d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutRestoring, store.SavedCheckoutSaved, restoreErr.Error(), d.clock.Wall())
		return fmt.Errorf("%s stays saved: %w", row.Path, restoreErr)
	case restoreErr != nil:
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, restoreErr.Error(), d.clock.Wall())
		return fmt.Errorf("putting %s back did not verify; it stays there for inspection and its saved work stays at %s: %w", row.Path, row.Ref, restoreErr)
	}
	crashpoint.At(pausepoint.SavedCheckoutRestored)
	pausepoint.At(pausepoint.SavedCheckoutRestored)
	if err := d.setUpRestoredCheckout(mutateCtx, row); err != nil {
		if undoErr := d.takeBackRestore(mutateCtx, row, err, lease); undoErr != nil {
			return undoErr
		}
		return fmt.Errorf("%s stays saved, because setting it up again failed: %w", row.Path, err)
	}
	d.finishRestore(protection, row, lease)
	return nil
}

func (d *Daemon) setUpRestoredCheckout(ctx context.Context, row store.SavedCheckout) error {
	if len(row.Setup) == 0 {
		return nil
	}
	if err := d.restoreWorktreeSetup(ctx, row); err != nil {
		return err
	}
	return d.gitExecution().Run(ctx, gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.MatchesSavedCheckout(ctx, row.MainRepo, gitSavedCheckout(row), true)
	})
}

func (d *Daemon) takeBackRestore(ctx context.Context, row store.SavedCheckout, cause error, lease *checkoutLease) error {
	ctx = context.WithoutCancel(ctx)
	undoErr := d.runCheckoutMutation(ctx, lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.TakeBackRestore(ctx, row.MainRepo, row.Path)
	})
	if undoErr != nil {
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, cause.Error(), d.clock.Wall())
		return fmt.Errorf("setting %s up again failed (%v), and taking it back out failed too; its saved work stays at %s: %w", row.Path, cause, row.Ref, undoErr)
	}
	if _, err := d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutRestoring, store.SavedCheckoutSaved, cause.Error(), d.clock.Wall()); err != nil {
		return fmt.Errorf("%s was taken back out after %v, but recording it as saved failed: %w", row.Path, cause, err)
	}
	return nil
}

func (d *Daemon) finishRestore(protection foregroundCleanupProtection, row store.SavedCheckout, lease *checkoutLease) {
	ctx := context.WithoutCancel(protection.Context())
	releaseErr := d.runCheckoutMutation(ctx, lease, checkoutKey{path: row.Path, mainRepo: row.MainRepo, branch: row.Branch}, gitTask{Kind: gitTaskWorktreeMutation, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.ReleaseSavedCheckout(ctx, row.MainRepo, gitSavedCheckout(row))
	})
	if releaseErr != nil {
		d.logf("worktree %s: put back, but releasing %s failed: %v", row.Path, row.Ref, releaseErr)
	}
	crashpoint.At(pausepoint.SavedCheckoutReleased)
	if err := d.store.ForgetSavedCheckout(row.Generation); err != nil {
		d.logf("worktree %s: put back, but forgetting generation %s failed: %v", row.Path, row.Generation, err)
	}
	d.registerCreatedWorktree(protection, row.MainRepo, row.Path, row.Branch, row.Plugins)
}

func (d *Daemon) claimLeftoverSaves() []store.SavedCheckout {
	rows, err := d.store.UnsettledSavedCheckouts()
	if err != nil {
		d.logf("saved checkouts: reading the unsettled ones failed: %v", err)
		return nil
	}
	d.checkoutCoord.claimLeftovers(rows)
	return rows
}

func (d *Daemon) settleLeftoverSaves(rows []store.SavedCheckout) {
	defer pausepoint.At(pausepoint.SavedCheckoutsSettled)
	for _, row := range rows {
		err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(protection foregroundCleanupProtection) error {
			lease, err := d.checkoutCoord.acquireSettling(protection.Context(), row)
			if err != nil {
				d.checkoutCoord.leftoverSettled(row.Generation)
				return err
			}
			defer lease.release()
			defer d.checkoutCoord.leftoverSettled(row.Generation)
			return d.settleSavedCheckout(protection, row, lease)
		})
		if err != nil {
			d.logf("saved checkout %s at %s (%s): %v", row.Generation, row.Path, row.Phase, err)
		}
	}
}

func (d *Daemon) isWorktreeOfRepo(ctx context.Context, mainRepo, path string) (bool, error) {
	wantPath := localMachine().canonicalize(path).path
	wantRepo := localMachine().canonicalize(mainRepo).path
	return gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (bool, error) {
		entries, err := client.ObserveLiveWorktrees(ctx, wantRepo)
		if err != nil {
			return false, err
		}
		listed := false
		for _, entry := range entries {
			if entry.Path == wantPath && entry.Path != wantRepo {
				listed = true
				break
			}
		}
		if !listed {
			return false, nil
		}
		root, err := client.GetRepoRoot(ctx, wantPath)
		if err != nil {
			return false, nil
		}
		return root == wantPath, nil
	})
}

func (d *Daemon) settleSavedCheckout(protection foregroundCleanupProtection, row store.SavedCheckout, lease *checkoutLease) error {
	_, statErr := os.Lstat(row.Path)
	missing := errors.Is(statErr, fs.ErrNotExist)
	switch {
	case row.Phase == store.SavedCheckoutSaving && row.Commit == "":
		return d.forgetUnrecordedSave(protection.Context(), row, lease)
	case row.Phase == store.SavedCheckoutSaving && missing:
		wt := d.store.GetWorktree(row.Path)
		if wt == nil {
			wt = &store.Worktree{Path: row.Path, MainRepo: row.MainRepo, Branch: row.Branch}
		}
		if failure := d.finishInterruptedRemoval(protection, wt, row, lease); failure != nil {
			return failure.err
		}
		d.recordWorktreeRemoval(wt, interruptedRemoval, d.clock.Wall())
		return nil
	case row.Phase == store.SavedCheckoutSaving:
		d.releaseUnusedGeneration(protection.Context(), row, gitSavedCheckout(row), lease)
		return nil
	case missing:
		_, err := d.store.MoveSavedCheckout(row.Generation, store.SavedCheckoutRestoring, store.SavedCheckoutSaved, "", d.clock.Wall())
		return err
	}
	refCommit, err := gitValue(protection.Context(), d.gitExecution(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) (string, error) {
		return client.SavedRefCommit(ctx, row.MainRepo, row.Ref)
	})
	if err != nil {
		return err
	}
	if refCommit == "" {
		valid, err := d.isWorktreeOfRepo(protection.Context(), row.MainRepo, row.Path)
		if err != nil {
			return err
		}
		if valid {
			d.finishRestore(protection, row, lease)
			return nil
		}
		reason := fmt.Sprintf("saved ref %s is gone and %s is not a valid worktree of %s", row.Ref, row.Path, row.MainRepo)
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, reason, d.clock.Wall())
		return fmt.Errorf("left for an explicit recovery: %s", reason)
	}
	if len(row.Setup) > 0 {
		if row.Failure != "" {
			return fmt.Errorf("left for an explicit recovery: %s", row.Failure)
		}
		matchErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
			return client.MatchesSavedCheckout(ctx, row.MainRepo, gitSavedCheckout(row), true)
		})
		if matchErr != nil {
			_ = d.store.NoteSavedCheckoutFailure(row.Generation, matchErr.Error(), d.clock.Wall())
			return fmt.Errorf("left for an explicit recovery: %w", matchErr)
		}
		return d.takeBackRestore(protection.Context(), row, errors.New("attn stopped before its plugins finished setting it up again"), lease)
	}
	matchErr := d.gitExecution().Run(protection.Context(), gitTask{Kind: gitTaskWorktreeObserve, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) error {
		return client.MatchesSavedCheckout(ctx, row.MainRepo, gitSavedCheckout(row), false)
	})
	if matchErr != nil {
		_ = d.store.NoteSavedCheckoutFailure(row.Generation, matchErr.Error(), d.clock.Wall())
		return fmt.Errorf("left for an explicit recovery: %w", matchErr)
	}
	d.finishRestore(protection, row, lease)
	return nil
}
