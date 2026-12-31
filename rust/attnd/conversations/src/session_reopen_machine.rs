//! The part of a reopen that the machine of the session does: looking at its folder, and putting its worktree back.

use std::sync::Arc;

use attn_garden::garden::Execution;
use attn_git::checkout::{LocalPath, Verdict};
use attn_git::checkout_coordinator::{CheckoutKey, LeaseKind, UNFINISHED_CHECKOUT};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_git::{Error, Result};
use attn_harness::harness::DirMissing;
use attn_protocol::{
    CheckoutInspectMessage, CheckoutInspection, PathPresence, ReopenInspectMessage,
    ReopenInspection, ReopenTarget, ReopenWorktreeMessage, ReopenWorktreeResult, SavedPath,
    SessionReopenAction,
};
use attn_rt::{CancelCtx, pausepoint};

use crate::prelude::*;
use crate::session_reopen::{
    DIRECTORY_MISSING, DIRECTORY_PRESENT, DIRECTORY_UNAVAILABLE, DIRECTORY_UNKNOWN,
    SessionReopenVerdict, other_head_registered_at, reopen_directory_inside_worktree,
    subdir_within,
};
use attnd_base::pausepoints::{
    WORKTREE_RETURN_CLAIMING, WORKTREE_RETURN_FINISHED, WORKTREE_RETURN_STARTING,
};
use attnd_base::repositories::worktree_saved::SavedReturn;
use attnd_macros::methods;
use attnd_state::conversations::session_reopen::{BranchInspection, BranchState};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.machine(
        true,
        |d: Arc<Daemon>, ctx, m: ReopenInspectMessage| async move {
            Ok(d.inspect_reopen_here(&ctx, m).await?)
        },
    );
    c.machine(
        false,
        |d: Arc<Daemon>, ctx, m: ReopenWorktreeMessage| async move {
            Ok(d.recreate_reopen_here(&ctx, m).await?)
        },
    );
}

/// A worktree that did not come back.
pub enum Stays {
    Refused(String),
    Failed(Error),
}

impl From<Error> for Stays {
    fn from(err: Error) -> Stays {
        Stays::Failed(err)
    }
}

type Returned<T> = std::result::Result<T, Stays>;

#[methods]
impl Daemon {
    fn machine_reopen_verdict(&self, target: &ReopenTarget) -> SessionReopenVerdict {
        SessionReopenVerdict {
            session_id: target.session_id.clone(),
            kind: target.kind.clone(),
            execution: Execution {
                session_id: target.session_id.clone(),
                machine: Some(self.store.machine_id().into()),
                cwd: target.cwd.clone(),
                agent: target.agent.clone(),
                branch: target.branch.clone(),
                repository_root: SavedPath::new(target.repository.clone()),
                repository_subdir: target.repository_subdir.clone(),
                ..Execution::default()
            },
            resume: target.conversation.clone(),
            directory_state: DIRECTORY_UNKNOWN.into(),
            ..SessionReopenVerdict::default()
        }
    }

    async fn inspect_reopen_here(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: ReopenInspectMessage,
    ) -> Result<ReopenInspection> {
        let (launch, merged) = (msg.has_launch_intent, msg.branch_merged);
        let verdict = self.decide_reopen_here(ctx, &msg.target, launch, merged);
        let verdict = verdict.await?;
        Ok(ReopenInspection {
            verdict: verdict.wire(),
            conversation_gone: verdict.conversation_gone,
            recreate_path: verdict.recreate_path,
            remote: verdict.inspection.remote,
            stale_registration: verdict.inspection.stale_registration,
        })
    }

    async fn decide_reopen_here(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &ReopenTarget,
        has_launch_intent: bool,
        branch_merged: bool,
    ) -> Result<SessionReopenVerdict> {
        let mut verdict = self.machine_reopen_verdict(target);
        verdict.branch_merged = branch_merged;
        let cwd = LocalPath::saved_here(&target.cwd, "the home asked the machine of the session");
        if !cwd.as_str().trim().is_empty() {
            let checkouts = &self.repositories.checkouts;
            if checkouts.covering_restore(cwd.as_str()).await.is_some() {
                self.decide_while_put_back(&mut verdict, cwd.as_str(), has_launch_intent)
                    .await;
                return Ok(verdict);
            }
            let asked = CheckoutInspectMessage {
                cwd: target.cwd.clone(),
                ..CheckoutInspectMessage::new()
            };
            let directory = Verdict::decide(self.inspect_checkout(ctx, asked).await);
            let mut state = DIRECTORY_UNAVAILABLE;
            if let Some(err) = directory.error() {
                verdict.reason = match err.is_named(UNFINISHED_CHECKOUT) {
                    true => err.to_string(),
                    false => format!("its directory cannot be opened: {err}"),
                };
            } else if directory.missing() {
                state = DIRECTORY_MISSING;
            } else if directory.present() {
                state = DIRECTORY_PRESENT;
                let current = directory.inspection().branch.trim();
                let saved = target.branch.trim();
                if !current.is_empty() && !saved.is_empty() && current != saved {
                    verdict.warning =
                        format!("it is on branch {current} now; the session ran on {saved}");
                }
            }
            verdict.directory_state = state.into();
            verdict.directory = directory;
        }
        self.decide_reopen_place(ctx, &mut verdict, has_launch_intent)
            .await?;
        Ok(verdict)
    }

    async fn decide_while_put_back(
        &self,
        verdict: &mut SessionReopenVerdict,
        cwd: &str,
        has_launch_intent: bool,
    ) {
        verdict.directory_state = DIRECTORY_MISSING.into();
        verdict.directory = Verdict::decide(Ok(CheckoutInspection::new(
            SavedPath::new(cwd),
            PathPresence::Missing,
        )));
        let conversation = self.reopen_conversation(
            verdict,
            DirMissing::PendingWorktreeRestore,
            has_launch_intent,
        );
        if let Err(why) = conversation.await {
            verdict.reason = why;
            return;
        }
        verdict.pending = format!("attn is putting the worktree of {cwd} back now");
        verdict.can_reopen(verdict.pending.clone());
    }

    async fn recreate_reopen_here(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: ReopenWorktreeMessage,
    ) -> Result<ReopenWorktreeResult> {
        pausepoint::at(WORKTREE_RETURN_STARTING).await;
        let maintenance = &self.repositories.maintenance;
        let ctx = ctx.without_cancel();
        let protection = maintenance.protect_from_automatic_cleanup(&ctx).await;
        let returned = match self.recreate_protected(&protection, &msg).await {
            Ok(returned) => Ok(returned),
            Err(Stays::Refused(why)) => Ok(ReopenWorktreeResult {
                refused: Some(why),
                ..ReopenWorktreeResult::default()
            }),
            Err(Stays::Failed(err)) => Err(err),
        };
        drop(protection);
        let failed = returned.as_ref().err().map(Error::to_string);
        pausepoint::done(WORKTREE_RETURN_FINISHED, failed.as_deref()).await;
        returned
    }

    /// The verdict on a worktree that has to come back. None when its folder is there.
    async fn decide_return(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &ReopenWorktreeMessage,
    ) -> Returned<Option<SessionReopenVerdict>> {
        let (target, checkouts) = (&msg.target, &self.repositories.checkouts);
        let (id, action) = (&target.session_id, &msg.action);
        loop {
            let target_cwd =
                LocalPath::saved_here(&target.cwd, "the home asked the machine of the session");
            let named = CheckoutKey::of(target_cwd.as_str(), &target.repository, &target.branch);
            let key = CheckoutKey::default().merged(named).await;
            let shared = self.shared_checkout_key(ctx, target_cwd.as_str()).await;
            checkouts
                .await_restore(ctx, key.merged(shared).await)
                .await?;
            let decided = self.decide_reopen_here(ctx, target, true, false).await?;
            if !decided.pending.is_empty() {
                if checkouts
                    .covering_restore(target_cwd.as_str())
                    .await
                    .is_some()
                {
                    continue;
                }
                return Err(Error::new(decided.pending).into());
            }
            if decided.directory_state == DIRECTORY_PRESENT {
                return Ok(None);
            }
            let reason = &decided.reason;
            if *action == SessionReopenAction::Reopen {
                if !decided.reopenable || decided.directory_state != DIRECTORY_MISSING {
                    return Err(Stays::Refused(format!(
                        "the worktree of session {id} cannot come back: {reason}"
                    )));
                }
            } else if decided.saved.is_some() || !decided.offers(action) {
                return Err(Stays::Refused(format!(
                    "the worktree of session {id} cannot come back with {action}: {reason}"
                )));
            }
            return Ok(Some(decided));
        }
    }

    async fn recreate_protected(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        msg: &ReopenWorktreeMessage,
    ) -> Returned<ReopenWorktreeResult> {
        let (ctx, target) = (protection.ctx(), &msg.target);
        let already_there = || ReopenWorktreeResult {
            cwd: target.cwd.as_unverified_str().into(),
            ..ReopenWorktreeResult::default()
        };
        let id = &target.session_id;
        let refused = |why| {
            Stays::Refused(format!(
                "the worktree of session {id} cannot come back: {why}"
            ))
        };
        let Some(decided) = self.decide_return(ctx, msg).await? else {
            return Ok(already_there());
        };
        let mut verdict = self.machine_reopen_verdict(target);
        verdict.recreate_path = decided.recreate_path;
        verdict.execution.repository_subdir =
            subdir_within(&verdict.recreate_path, target.cwd.as_unverified_str());
        let had_saved = decided.saved.is_some();
        let saved_at = decided.saved.map(|row| row.path);
        let root = &saved_at.unwrap_or_else(|| verdict.recreate_path.clone());
        pausepoint::at(WORKTREE_RETURN_CLAIMING).await;
        let (repository, branch) = (&target.repository, &target.branch);
        let key = CheckoutKey {
            extra_path: verdict.recreate_path.clone(),
            ..CheckoutKey::of(root, repository, branch)
        };
        let checkouts = &self.repositories.checkouts;
        let claimed = checkouts.acquire_exclusive(ctx, key, LeaseKind::Restoring);
        let mut lease = claimed.await?;
        let cwd = LocalPath::saved_here(&target.cwd, "the home asked the machine of the session");
        self.require_finished_checkout_claimed(cwd.as_str()).await?;
        if Verdict::local(&cwd).await.present() {
            return Ok(already_there());
        }
        match self.prepare_restore_path_claimed(root).await? {
            SavedReturn::Pending(why) => return Err(Error::new(why).into()),
            SavedReturn::Refused(why) => return Err(refused(why)),
            SavedReturn::Nothing | SavedReturn::Saved(_) => {}
        }
        let back = self.saved_return_for_claimed(repository, root, branch);
        let path = match back.await? {
            SavedReturn::Pending(why) => return Err(Error::new(why).into()),
            SavedReturn::Refused(why) => return Err(refused(why)),
            SavedReturn::Saved(_) if msg.action != SessionReopenAction::Reopen => {
                return Err(Stays::Refused(format!(
                    "the worktree of session {id} cannot come back with {}: attn holds saved work there",
                    msg.action
                )));
            }
            SavedReturn::Saved(row) => {
                if let Some(occupant) = self.checkout_of_branch(ctx, &row).await? {
                    let branch = &row.branch;
                    let why = format!("branch {branch} is checked out at {occupant}");
                    return Err(refused(why));
                }
                if let Some(moved) = self.check_saved_tip(ctx, &row).await? {
                    return Err(refused(moved));
                }
                self.restore_saved_checkout(protection, &row, &lease)
                    .await?;
                row.path
            }
            SavedReturn::Nothing => {
                let fresh = self.branch_availability(ctx, repository, branch).await?;
                if !can_come_from(&fresh, &msg.action) {
                    return Err(refused(match had_saved {
                        true => "its saved checkout is no longer available".into(),
                        false => format!("branch {branch} is no longer available"),
                    }));
                }
                if let Some(head) = other_head_registered_at(&fresh, root).await {
                    return Err(refused(format!(
                        "git still has a worktree on {head} registered at {root}"
                    )));
                }
                verdict.inspection = fresh;
                let action = &msg.action;
                self.recreate_reopen_worktree_protected(protection, &verdict, action, &mut lease)
                    .await?
            }
        };
        let root_allowed = msg.action != SessionReopenAction::Reopen;
        let cwd = reopen_directory_inside_worktree(&path, &verdict.execution, root_allowed);
        verdict.execution.cwd = SavedPath::new(cwd.await?);
        let cwd = LocalPath::saved_here(&verdict.execution.cwd, "this machine just put it back");
        let missing = DirMissing::from_verdict(&Verdict::local(&cwd).await);
        if let Err(why) = self.reopen_conversation(&mut verdict, missing, true).await {
            let failed = format!("cannot reopen after restoring the worktree: {why}");
            return Err(Error::new(failed).into());
        }
        Ok(ReopenWorktreeResult {
            path,
            cwd: verdict.execution.cwd.into_unverified_string(),
            refused: None,
        })
    }
}

fn can_come_from(branch: &BranchInspection, action: &SessionReopenAction) -> bool {
    let free =
        !branch.repo_missing && branch.state != BranchState::Gone && !branch.already_checked_out;
    free && match action {
        SessionReopenAction::FetchRecreateAndReopen => !branch.remote.is_empty(),
        SessionReopenAction::Reopen
        | SessionReopenAction::RecreateWorktreeAndReopen
        | SessionReopenAction::Unrecognized(_) => branch.state == BranchState::Local,
    }
}
