use std::sync::Arc;
use std::time::SystemTime;

use attn_git::Result;
use attn_git::checkout_coordinator::{CheckoutKey, CheckoutLease, LeaseKind};
use attn_git::git::WorktreeState;
use attn_git::git_executor::GitLane;
use attn_git::worktree_maintenance::{CleanupProtection, SweepLease};
use attn_rt::CancelCtx;
use attn_store::worktree_removal_policy::{RemovalAction, RemovalDecision, WorktreeHold, may_go};
use attn_store::worktree_verdict::{SweepVerdict, held_for_contents};
use attn_store::{
    WORKTREE_SWEEP_LEAVING, WORKTREE_SWEEP_SCHEDULED, WORKTREE_SWEEP_UNKNOWN, Worktree,
};

use crate::prelude::*;
use crate::worktree_removal_preview::{Decider, Volumes};
use crate::worktree_sweep::{SWEEP_OFF_REASON, SweepCounts};
use crate::worktree_sweep_start::{SweepStart, merged};
use attnd_base::repositories::worktree::DeleteOptions;
use attnd_base::repositories::worktree_saved::RemovalFailure;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub enum SecondLook {
    Removed,
    Keep(SweepVerdict),
}

#[methods]
impl Daemon {
    /// Removes the worktrees that are idle for long, or for some days while their disk runs low.
    pub(super) async fn sweep_by_policy(
        self: &Arc<Self>,
        lease: &SweepLease,
        now: SystemTime,
        counts: &mut SweepCounts,
    ) -> Result<()> {
        let save_unfinished = self.sweep_saves_unfinished_changes();
        let mut start = match self.worktree_sweep_enabled() {
            true => self.sweep_start(lease.ctx()).await,
            false => SweepStart::Stays(WorktreeHold {
                status: WORKTREE_SWEEP_SCHEDULED,
                why: SWEEP_OFF_REASON.into(),
            }),
        };
        let decider = Decider::Sweep {
            start: &start,
            save_unfinished,
        };
        let mut plan = self
            .decide_worktree_removals(lease.ctx(), now, &decider)
            .await?;
        let first = start.asks_what_is_merged();
        let goes = |decision: &RemovalDecision| decision.action != RemovalAction::Keep;
        if matches!(start, SweepStart::Untold) {
            let going = plan.rows.iter().zip(&plan.decisions);
            let unmerged = going.filter(|(wt, decision)| goes(decision) && !merged(wt));
            let unmerged = unmerged.count();
            if unmerged > 0 {
                start = self.tell_sweep_start(lease.ctx(), unmerged).await;
            }
        }
        let going = plan.rows.iter().zip(&mut plan.decisions);
        for (wt, decision) in going.filter(|(_, decision)| goes(decision)) {
            if let Some(hold) = start.hold(merged(wt)) {
                decision.action = RemovalAction::Keep;
                decision.status = hold.status;
                decision.reasons = vec![hold.why.clone()];
            } else if first && merged(wt) {
                let idle = decision.reasons.first().cloned().unwrap_or_default();
                decision.reasons = vec![format!("merged ({}), {idle}", wt.merged_signal)];
            }
        }
        for (mut wt, decision) in plan.rows.into_iter().zip(plan.decisions) {
            let reason = decision.reasons.first().cloned().unwrap_or_default();
            if decision.action == RemovalAction::Keep {
                if !held_for_contents(decision.status) {
                    let verdict = SweepVerdict {
                        status: decision.status,
                        reason,
                        at: match decision.status {
                            WORKTREE_SWEEP_LEAVING => start.until(),
                            _ => decision.eligible_at,
                        },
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
            self.settle_swept(removed, &wt, &removal, now, counts)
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
        let removed = self
            .save_and_remove_checkout(&protection, wt, removal, claimed)
            .await;
        removed.map(|_| SecondLook::Removed)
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
