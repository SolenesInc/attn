use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_git::Result;
use attn_git::checkout_coordinator::{CheckoutKey, CheckoutLease, LeaseKind};
use attn_git::git::WorktreeState;
use attn_git::git_executor::GitLane;
use attn_git::worktree_maintenance::{CleanupProtection, SweepLease};
use attn_rt::CancelCtx;
use attn_rt::golang::parse_rfc3339;
use attn_store::{
    WORKTREE_SWEEP_KEPT_DIRTY, WORKTREE_SWEEP_KEPT_UNSAVEABLE, WORKTREE_SWEEP_SCHEDULED,
    WORKTREE_SWEEP_UNKNOWN, Worktree,
};

use super::worktree::DeleteOptions;
use super::worktree_removal_policy::{RemovalAction, RemovalDecision, WorktreeHold, may_go};
use super::worktree_removal_preview::{Decider, Volumes};
use super::worktree_saved::{Removal, RemovalFailure};
use super::worktree_sweep::{SweepCounts, SweepVerdict};
use crate::daemon::Daemon;

// How long the sweep trusts what it read inside a worktree it kept for its contents. Receipt (s-gapd6w, 2026-12-16): reading
// the contents of 63 backend-heavy candidates took 3 min 34 s on the Mac, so reading them every hour would keep the disk busy
// while idle.
pub const CONTENTS_RECHECK: Duration = Duration::from_secs(24 * 60 * 60);

/// The status when it is one that a look at the contents gave.
fn status_from_contents(status: &str) -> Option<&'static str> {
    [WORKTREE_SWEEP_KEPT_DIRTY, WORKTREE_SWEEP_KEPT_UNSAVEABLE]
        .into_iter()
        .find(|from_contents| *from_contents == status)
}

pub fn held_for_contents(status: &str) -> bool {
    status_from_contents(status).is_some()
}

pub fn kept_verdict(hold: WorktreeHold, now: SystemTime) -> SweepVerdict {
    SweepVerdict {
        status: hold.status,
        at: held_for_contents(hold.status).then(|| now + CONTENTS_RECHECK),
        reason: hold.why,
    }
}

/// What an earlier look at the contents found, while that is still trusted.
pub fn kept_for_contents(
    row: &Worktree,
    last_use: Option<SystemTime>,
    now: SystemTime,
    save_unfinished: bool,
) -> Option<WorktreeHold> {
    let status = status_from_contents(&row.sweep_status)?;
    if save_unfinished && status == WORKTREE_SWEEP_KEPT_DIRTY {
        return None;
    }
    let next = parse_rfc3339(&row.sweep_at)?;
    let looked = next - CONTENTS_RECHECK;
    // The table keeps whole seconds, so a use within the second of the look is not a later one.
    let used_since = last_use.is_some_and(|used| used >= looked + Duration::from_secs(1));
    (now < next && !used_since).then(|| WorktreeHold {
        status,
        why: row.sweep_reason.clone(),
    })
}

enum SecondLook {
    Removed,
    Keep(SweepVerdict),
}

impl Daemon {
    /// Removes the worktrees that are idle for long, or for some days while their disk runs low.
    pub(super) async fn sweep_by_policy(
        self: &Arc<Self>,
        lease: &SweepLease,
        now: SystemTime,
        counts: &mut SweepCounts,
    ) -> Result<()> {
        let save_unfinished = self.sweep_saves_unfinished_changes();
        let decider = Decider::Sweep {
            on: self.worktree_sweep_enabled(),
            save_unfinished,
        };
        let plan = self
            .decide_worktree_removals(lease.ctx(), now, &decider)
            .await?;
        for (mut wt, decision) in plan.rows.into_iter().zip(plan.decisions) {
            let reason = decision.reasons.first().cloned().unwrap_or_default();
            if decision.action == RemovalAction::Keep {
                if !held_for_contents(decision.status) {
                    let verdict = SweepVerdict {
                        status: decision.status,
                        reason,
                        at: decision.eligible_at,
                    };
                    self.record_sweep_verdict(&wt, verdict).await;
                }
                counts.kept += 1;
                continue;
            }
            let removal = DeleteOptions {
                action: "removed".into(),
                reason,
                save_unfinished,
                ..DeleteOptions::default()
            };
            let planned = plan.states.get(&wt.path).cloned().unwrap_or_default();
            let removed = self
                .remove_by_policy(lease, &planned, &decision, &mut wt, &removal, now)
                .await;
            let removed = match removed {
                Ok(SecondLook::Keep(verdict)) => {
                    self.record_sweep_verdict(&wt, verdict).await;
                    counts.kept += 1;
                    continue;
                }
                Ok(SecondLook::Removed) => Ok(()),
                Err(failed) => Err(failed),
            };
            let again = Some(CONTENTS_RECHECK);
            self.settle_swept(removed, &wt, &removal, again, now, counts)
                .await?;
        }
        Ok(())
    }

    async fn remove_by_policy(
        self: &Arc<Self>,
        lease: &SweepLease,
        planned: &WorktreeState,
        decision: &RemovalDecision,
        wt: &mut Worktree,
        removal: &DeleteOptions,
        now: SystemTime,
    ) -> std::result::Result<SecondLook, RemovalFailure> {
        let protection = lease.try_automatic_removal()?;
        let ctx = protection.ctx();
        let checkouts = &self.repositories.checkouts;
        let key = CheckoutKey::of(&wt.path, &wt.main_repo, &wt.branch);
        let claimed = checkouts
            .acquire_exclusive(ctx, key, LeaseKind::Removing)
            .await?;
        let again = self
            .decide_removal_again(ctx, planned, decision, now, &claimed)
            .await;
        if let Some(verdict) = again {
            return Ok(SecondLook::Keep(verdict));
        }
        self.require_restored_checkout(wt).await?;
        let removed: Removal<()> = self
            .save_and_remove_checkout(&protection, wt, removal, claimed)
            .await;
        removed.map(|()| SecondLook::Removed)
    }

    /// Why the worktree stays after all, now that nothing else can touch it.
    async fn decide_removal_again(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        planned: &WorktreeState,
        decided: &RemovalDecision,
        now: SystemTime,
        ignore: &CheckoutLease,
    ) -> Option<SweepVerdict> {
        let Some(row) = self.store.worktree(&planned.path).await else {
            let reason = "attn stopped tracking it before its removal";
            return Some(SweepVerdict::unknown(reason));
        };
        let rows = std::slice::from_ref(&row);
        let evidence = self
            .read_worktree_evidence(ctx, rows, GitLane::Interactive)
            .await;
        if let Some(state) = evidence.states.get(&row.path)
            && (&state.branch, &state.head_sha, state.detached)
                != (&planned.branch, &planned.head_sha, planned.detached)
        {
            let reason = "it changed since this pass looked at it, so the next pass decides again";
            return Some(SweepVerdict::of(WORKTREE_SWEEP_UNKNOWN, reason));
        }
        let mut candidate = evidence.of(ctx, self, &row, now, Some(ignore)).await;
        let vitals = self
            .machine_vitals(ctx, std::slice::from_ref(&row.path))
            .await;
        let disks = vitals.map(|vitals| vitals.disks).unwrap_or_default();
        let volumes = Volumes::read(&disks);
        candidate.volume = volumes.volume_of(&row.path);
        if let Some(hold) = candidate.holds.first() {
            return Some(SweepVerdict::of(hold.status, hold.why.clone()));
        }
        if candidate.last_use > decided.last_use {
            let reason = "used since this pass decided, so the next pass decides again";
            return Some(SweepVerdict::of(WORKTREE_SWEEP_SCHEDULED, reason));
        }
        let idle = self.worktree_sweep_idle();
        (!may_go(&candidate, &volumes.free, now, idle)).then(|| {
            let reason = "its volume has enough free space again";
            SweepVerdict::of(WORKTREE_SWEEP_SCHEDULED, reason)
        })
    }
}
