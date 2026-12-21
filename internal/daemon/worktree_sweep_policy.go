package daemon

import (
	"context"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

// worktreeContentsRecheck is how long the sweep trusts what it read inside a worktree it kept for
// its contents. Receipt (s-gapd6w, 2026-12-16): reading the contents of 63 backend-heavy candidates
// took 3 min 34 s on the Mac, so reading them every hour would keep the disk busy while idle.
const worktreeContentsRecheck = 24 * time.Hour

func (d *Daemon) sweepsByPolicy() bool {
	return d.on(setting.IdleWorktreeCleanupEnabled) && d.home.Active()
}

func (d *Daemon) sweepSavesUnfinishedChanges() bool {
	return d.on(setting.WorktreeSweepDirtyEnabled)
}

func (d *Daemon) sweepByPolicy(lease *worktreeSweepLease, now time.Time) (removed, kept int, err error) {
	saveUnfinished := d.sweepSavesUnfinishedChanges()
	sweeping := d.worktreeSweepEnabled()
	plan, err := d.decideWorktreeRemovals(lease.Context(), now, worktreeDecision{
		lane:  gitDeferred,
		dirty: saveUnfinished,
		known: func(row *store.Worktree, lastUse time.Time) (worktreeHold, bool) {
			if !sweeping {
				return worktreeHold{status: store.WorktreeSweepScheduled, why: "eligible now; the sweep is off (Settings › Files and locations › Worktree sweep)"}, true
			}
			return keptForContents(row, lastUse, now, saveUnfinished)
		},
		read: func(row *store.Worktree, holds []worktreeHold) {
			if len(holds) > 0 && heldForContents(holds[0].status) {
				d.recordSweepVerdict(row, keptVerdict(holds[0].status, holds[0].why, now), now)
			}
		},
	})
	if err != nil {
		return 0, 0, err
	}
	for i, decision := range plan.decisions {
		wt := plan.rows[i]
		if decision.action == worktreeRemovalKeep {
			if !heldForContents(decision.status) {
				d.recordSweepVerdict(wt, sweepVerdict{decision.status, decision.reasons[0], decision.eligibleAt}, now)
			}
			kept++
			continue
		}
		removal := deleteWorktreeOptions{RemovalAction: "removed", RemovalReason: decision.reasons[0], SaveUnfinished: saveUnfinished}
		planned := plan.states[wt.Path]
		var keptOnSecondLook *sweepVerdict
		deleteErr := lease.TryAutomaticRemoval(func(protection automaticWorktreeCleanupProtection) error {
			checkoutLease, err := d.checkoutCoord.acquireExclusive(protection.Context(), checkoutKey{path: wt.Path, mainRepo: wt.MainRepo, branch: wt.Branch}, checkoutLeaseRemoving)
			if err != nil {
				return err
			}
			defer checkoutLease.release()
			if verdict, keep := d.decideRemovalAgain(protection.Context(), planned, decision, now, checkoutLease); keep {
				keptOnSecondLook = &verdict
				return nil
			}
			if err := d.requireRestoredCheckout(wt); err != nil {
				return err
			}
			if failure := d.saveAndRemoveCheckout(protection, wt, removal, checkoutLease); failure != nil {
				return failure.err
			}
			return nil
		})
		if errors.Is(deleteErr, errAutomaticWorktreeCleanupPreempted) {
			return removed, kept, deleteErr
		}
		if deleteErr == nil && keptOnSecondLook != nil {
			d.recordSweepVerdict(wt, *keptOnSecondLook, now)
			kept++
			continue
		}
		var unremovable *keptCheckoutError
		if errors.As(deleteErr, &unremovable) {
			d.recordSweepVerdict(wt, keptVerdict(unremovable.sweepStatus(), unremovable.why, now), now)
			kept++
			continue
		}
		if deleteErr != nil {
			d.recordSweptWorktreeFailure(wt, deleteErr, now)
			kept++
			continue
		}
		d.recordWorktreeRemoval(wt, removal, now)
		d.logf("worktree sweep: reclaimed %s (%s)", wt.Path, decision.reasons[0])
		removed++
	}
	return removed, kept, nil
}

func heldForContents(status store.WorktreeSweepStatus) bool {
	return status == store.WorktreeSweepKeptDirty || status == store.WorktreeSweepKeptUnsaveable
}

func keptVerdict(status store.WorktreeSweepStatus, why string, now time.Time) sweepVerdict {
	if heldForContents(status) {
		return sweepVerdict{status, why, now.Add(worktreeContentsRecheck)}
	}
	return sweepVerdict{status, why, time.Time{}}
}

func keptForContents(row *store.Worktree, lastUse, now time.Time, saveUnfinished bool) (worktreeHold, bool) {
	if !heldForContents(row.SweepStatus) || (saveUnfinished && row.SweepStatus == store.WorktreeSweepKeptDirty) {
		return worktreeHold{}, false
	}
	next, err := time.Parse(time.RFC3339, row.SweepAt)
	if err != nil || !now.Before(next) || lastUse.Truncate(time.Second).After(next.Add(-worktreeContentsRecheck)) {
		return worktreeHold{}, false
	}
	return worktreeHold{status: row.SweepStatus, why: row.SweepReason}, true
}

func (d *Daemon) decideRemovalAgain(ctx context.Context, planned git.WorktreeState, decided worktreeRemovalDecision, now time.Time, ignore *checkoutLease) (sweepVerdict, bool) {
	row := d.store.GetWorktree(planned.Path)
	if row == nil {
		return sweepVerdict{store.WorktreeSweepUnknown, "attn stopped tracking it before its removal", time.Time{}}, true
	}
	evidence := d.readWorktreeEvidence(ctx, []*store.Worktree{row}, gitInteractive)
	if state, listed := evidence.states[row.Path]; listed && (state.Branch != planned.Branch || state.HeadSHA != planned.HeadSHA || state.Detached != planned.Detached) {
		return sweepVerdict{store.WorktreeSweepUnknown, "it changed since this pass looked at it, so the next pass decides again", time.Time{}}, true
	}
	candidate := evidence.of(ctx, d, row, now, ignore)
	vitals, vitalsErr := d.vitals.Read(ctx, []string{row.Path}, true)
	volumeOf, volumes := worktreeVolumes(vitals.Disks, vitalsErr == nil)
	candidate.volume = volumeOf[row.Path]
	switch {
	case len(candidate.holds) > 0:
		return sweepVerdict{candidate.holds[0].status, candidate.holds[0].why, time.Time{}}, true
	case candidate.lastUse.After(decided.lastUse):
		return sweepVerdict{store.WorktreeSweepScheduled, "used since this pass decided, so the next pass decides again", time.Time{}}, true
	case !mayGo(candidate, volumes, now, d.worktreeSweepIdle()):
		return sweepVerdict{store.WorktreeSweepScheduled, "its volume has enough free space again", time.Time{}}, true
	}
	return sweepVerdict{}, false
}
