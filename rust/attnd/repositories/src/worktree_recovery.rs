//! Which profile may see and touch a worktree, and what a person does with the saved ones.

use std::sync::Arc;

use attn_foundation::command::{HandlerError, refuse};
use attn_git::checkout::{LocalPath, Verdict};
use attn_git::checkout_coordinator::{
    CheckoutKey, LeaseKind, canonical, checkout_mutation, path_at_or_below,
};
use attn_git::git::{ChangedFile, ChangedWork, SavedLoss};
use attn_git::git_executor::{GitLane, GitTask, GitTaskKind};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_git::{Error, Result};
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    ProfileRef, Response, SavedPath, SavedWorktree, SavedWorktreePhase, WorktreeDiscardMessage,
    WorktreeDiscardResult, WorktreeDiscardResultEvent, WorktreeLostCommit, WorktreeRecovery,
    WorktreeRecoveryAction, WorktreeRestoreMessage, WorktreeRestoreResult,
    WorktreeRestoreResultEvent, WorktreeSavedLoss, WorktreeUnsavedFile, WorktreeUnsavedPreview,
};
use attn_rt::CancelCtx;
use attn_rt::golang::{rfc3339, zero_time};
use attn_rt::receive::{Beside, From, Recovery, Refusal as Denial, Rules, SocketCaller};
use attn_rt::socket::Conn;
use attn_store::{SAVED_CHECKOUT_RESTORING, SAVED_CHECKOUT_SAVING, SavedCheckout};
use tokio::sync::OnceCell;

use crate::outcome;
use crate::prelude::*;
use crate::worktree_saved::in_git;
use attnd_api::repositories::worktree_recovery::{of_client_profile, while_connected};
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::repositories::worktree_recovery::{WorkedDirectory, WorktreeAccess};
use attnd_base::repositories::worktree_saved::{REOPEN, SavedReturn};
use attnd_base::repositories::worktree_surface::normalized;
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const UNAUTHORIZED: &str = "unauthorized";

/// How many files or commits a preview names before it counts the rest.
const PREVIEW_ITEMS: usize = 200;

#[methods]
impl WorktreeAccess {
    pub fn of(ctx: &CancelCtx, profile: &str) -> WorktreeAccess {
        WorktreeAccess {
            ctx: ctx.clone(),
            profile: profile.into(),
            worked: OnceCell::new(),
        }
    }

    pub async fn worked(&self, d: &Arc<Daemon>) -> Result<&[WorkedDirectory]> {
        let read = async {
            let work = d.work_on_this_machine(&self.ctx).await.inspect_err(|err| {
                d.logf(&format!(
                    "worktree access: reading which profiles worked where failed: {err}"
                ));
            })?;
            let mut worked = Vec::with_capacity(work.uses.len());
            for used in work.uses {
                let directories = &d.repositories.session_directories;
                let used_here =
                    LocalPath::saved_here(&used.directory, "work_on_this_machine lists no other");
                let directory = directories.canonical(used_here.as_str()).await;
                if !directory.is_empty() {
                    worked.push(WorkedDirectory {
                        profile: used.profile,
                        directory: SavedPath::new(directory),
                    });
                }
            }
            Ok(worked)
        };
        let worked = self.worked.get_or_init(|| read).await.as_ref();
        worked.map(Vec::as_slice).map_err(Error::clone)
    }

    /// Whether its sessions worked in the worktree, or nobody's did.
    pub async fn allows(&self, d: &Arc<Daemon>, host: &str, path: &str) -> bool {
        if self.profile.is_empty() || !d.is_here(host) {
            return false;
        }
        let Ok(worked) = self.worked(d).await else {
            return false;
        };
        let root = normalized(path).await;
        let mut inside = worked
            .iter()
            .filter(|used| path_at_or_below(used.directory.as_unverified_str(), &root))
            .peekable();
        inside.peek().is_none() || inside.any(|used| used.profile == self.profile)
    }

    pub async fn owns(&self, d: &Arc<Daemon>, row: &SavedCheckout) -> bool {
        match row.owner.as_str() {
            "" => self.allows(d, "", &row.path).await,
            owner => owner == self.profile,
        }
    }

    pub async fn allows_sweep_path(&self, d: &Arc<Daemon>, path: &str) -> bool {
        if self.profile.is_empty() {
            return true;
        }
        if !self.allows(d, "", path).await {
            return false;
        }
        let path = canonical(path).await;
        let saved = d
            .store
            .across_profiles(
                "worktree sweep access checks whether another profile owns saved checkouts at path",
            )
            .saved_checkouts_for("", &path, "")
            .await;
        !saved
            .unwrap_or_default()
            .iter()
            .any(|row| row.path == path && !row.owner.is_empty() && row.owner != self.profile)
    }

    /// Whose the save of the worktree is: the asker's if they worked in it or nobody did, else the one who did, and ""
    /// when several others did.
    pub async fn owner(&self, d: &Arc<Daemon>, path: &str) -> Result<String> {
        let root = normalized(path).await;
        let mut workers: Vec<&str> = Vec::new();
        for used in self.worked(d).await? {
            if path_at_or_below(used.directory.as_unverified_str(), &root)
                && !workers.contains(&&used.profile[..])
            {
                workers.push(&used.profile);
            }
        }
        Ok(match workers[..] {
            [] => self.profile.clone(),
            _ if workers.contains(&&self.profile[..]) => self.profile.clone(),
            [worker] => worker.into(),
            _ => String::new(),
        })
    }
}

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.app(
        Daemon::answer_worktree_restore,
        Beside,
        of_client_profile(|m: &WorktreeRestoreMessage| &m.profile),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_worktree_restore),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_worktree_discard,
        Beside,
        of_client_profile(|m: &WorktreeDiscardMessage| &m.profile),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_worktree_discard),
            ..Rules::default()
        },
    );
    c.socket_conn(
        Daemon::serve_worktree_restore,
        of_client_profile(|m: &WorktreeRestoreMessage| &m.profile),
        Recovery::Served,
    );
    c.socket_conn(
        Daemon::serve_worktree_discard,
        of_client_profile(|m: &WorktreeDiscardMessage| &m.profile),
        Recovery::Served,
    );
}

fn unsaved_files(files: &[ChangedFile]) -> Vec<WorktreeUnsavedFile> {
    let shown = files.iter().take(PREVIEW_ITEMS);
    let shown = shown.map(|file| WorktreeUnsavedFile {
        bytes: file.bytes,
        path: file.path.to_string(),
        status: file.status.clone(),
    });
    shown.collect()
}

fn omitted(all: usize) -> i64 {
    all.saturating_sub(PREVIEW_ITEMS) as i64
}

pub fn unsaved_preview(work: &ChangedWork) -> WorktreeUnsavedPreview {
    WorktreeUnsavedPreview {
        bytes: work.bytes(),
        files: unsaved_files(&work.files),
        omitted: omitted(work.files.len()),
        token: work.token.clone(),
    }
}

fn loss_preview(loss: &SavedLoss) -> WorktreeSavedLoss {
    let commits = loss.commits.iter().take(PREVIEW_ITEMS);
    let commits = commits.map(|lost| WorktreeLostCommit {
        commit: lost.commit.clone(),
        subject: lost.subject.clone(),
    });
    WorktreeSavedLoss {
        bytes: loss.bytes(),
        commits: commits.collect(),
        commits_omitted: omitted(loss.commits.len()),
        files: unsaved_files(&loss.files),
        files_omitted: omitted(loss.files.len()),
        token: loss.token.clone(),
    }
}

/// Why a restore or a discard did not happen, by the name that the app knows it under.
pub struct Refusal {
    kind: &'static str,
    why: String,
    occupied_by: Option<String>,
    loss: Option<Box<WorktreeSavedLoss>>,
}

fn refused<T>(kind: &'static str, why: impl Into<String>) -> std::result::Result<T, Refusal> {
    Err(Refusal {
        kind,
        why: why.into(),
        occupied_by: None,
        loss: None,
    })
}

fn failed(err: impl std::fmt::Display) -> Refusal {
    Refusal {
        kind: "failed",
        why: err.to_string(),
        occupied_by: None,
        loss: None,
    }
}

#[methods]
impl Daemon {
    /// The profile that a socket command about worktrees speaks for: the caller's own, else the one it names, else the
    /// only one there is.
    pub async fn socket_worktree_profile(
        &self,
        from: &SocketCaller,
        requested: &ProfileRef,
    ) -> std::result::Result<String, HandlerError> {
        let unnamed = requested.as_str().trim().is_empty();
        let own = self.profile_of_caller(from).await;
        if own.is_empty() {
            if self.enrollment_status().is_outpost() && unnamed {
                return Ok(String::new());
            }
            return Ok(self.requested_profile(requested).await?.id.into_inner());
        }
        if !unnamed && self.requested_profile(requested).await?.id.as_str() != own {
            let message = format!(
                "your session belongs to another profile than {}",
                requested.as_str().trim()
            );
            return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
        }
        Ok(own)
    }

    /// The profile of the calling session, or "".
    pub async fn profile_of_caller(&self, from: &SocketCaller) -> String {
        if !from.profile.is_empty() || from.session.is_empty() {
            return from.profile.clone();
        }
        let own = self.store.session_profile_id(&from.session).await;
        own.unwrap_or_default().into_inner()
    }

    async fn answer_worktree_restore(self: Arc<Self>, from: From<Self>, m: WorktreeRestoreMessage) {
        let ctx = self.life.ctx();
        let access = WorktreeAccess::of(ctx, &from.profile);
        let generation = m.generation.unwrap_or_default();
        let restored = self.restore_worktree(ctx, &access, &m.path, &generation);
        let result = WorktreeRestoreResultEvent {
            request_id: m.request_id,
            worktree_restore_result: restored.await,
            ..WorktreeRestoreResultEvent::new()
        };
        self.send_to_client(&from.client, &result);
    }

    fn refuse_worktree_restore(
        &self,
        client: &Arc<WsClient>,
        m: &WorktreeRestoreMessage,
        refusal: &Denial,
    ) {
        let refused = WorktreeRestoreResult {
            path: m.path.clone(),
            reason_kind: Some(UNAUTHORIZED.into()),
            error: Some(refusal.reason().into()),
            ..WorktreeRestoreResult::default()
        };
        let result = WorktreeRestoreResultEvent {
            request_id: m.request_id.clone(),
            worktree_restore_result: refused,
            ..WorktreeRestoreResultEvent::new()
        };
        self.send_to_client(client, &result);
    }

    async fn serve_worktree_restore(
        self: Arc<Self>,
        from: SocketCaller,
        m: WorktreeRestoreMessage,
        mut conn: Conn,
    ) {
        let profile = self.socket_worktree_profile(&from, profile_asked(&m.profile));
        let profile = match profile.await {
            Ok(profile) => profile,
            Err(err) => {
                let _ = conn.send(&outcome(Err(err.to_string()))).await;
                return;
            }
        };
        let generation = m.generation.unwrap_or_default();
        let restored = while_connected(&self, &mut conn, async |ctx| {
            let access = WorktreeAccess::of(&ctx, &profile);
            self.restore_worktree(&ctx, &access, &m.path, &generation)
                .await
        });
        let restored = restored.await;
        let answer = Response {
            ok: restored.success,
            error: restored.error.clone(),
            worktree_restore_result: Some(restored),
            ..Response::default()
        };
        let _ = conn.send(&answer).await;
    }

    async fn answer_worktree_discard(self: Arc<Self>, from: From<Self>, m: WorktreeDiscardMessage) {
        let ctx = self.life.ctx();
        let access = WorktreeAccess::of(ctx, &from.profile);
        let (generation, confirm) = (
            m.generation.unwrap_or_default(),
            m.confirm.unwrap_or_default(),
        );
        let discarded = self.discard_saved_worktree(ctx, &access, &m.path, &generation, &confirm);
        let result = WorktreeDiscardResultEvent {
            request_id: m.request_id,
            worktree_discard_result: discarded.await,
            ..WorktreeDiscardResultEvent::new()
        };
        self.send_to_client(&from.client, &result);
    }

    fn refuse_worktree_discard(
        &self,
        client: &Arc<WsClient>,
        m: &WorktreeDiscardMessage,
        refusal: &Denial,
    ) {
        let refused = WorktreeDiscardResult {
            path: m.path.clone(),
            reason_kind: Some(UNAUTHORIZED.into()),
            error: Some(refusal.reason().into()),
            ..WorktreeDiscardResult::default()
        };
        let result = WorktreeDiscardResultEvent {
            request_id: m.request_id.clone(),
            worktree_discard_result: refused,
            ..WorktreeDiscardResultEvent::new()
        };
        self.send_to_client(client, &result);
    }

    async fn serve_worktree_discard(
        self: Arc<Self>,
        from: SocketCaller,
        m: WorktreeDiscardMessage,
        mut conn: Conn,
    ) {
        let profile = self.socket_worktree_profile(&from, profile_asked(&m.profile));
        let profile = match profile.await {
            Ok(profile) => profile,
            Err(err) => {
                let _ = conn.send(&outcome(Err(err.to_string()))).await;
                return;
            }
        };
        let (generation, confirm) = (
            m.generation.unwrap_or_default(),
            m.confirm.unwrap_or_default(),
        );
        let discarded = while_connected(&self, &mut conn, async |ctx| {
            let access = WorktreeAccess::of(&ctx, &profile);
            self.discard_saved_worktree(&ctx, &access, &m.path, &generation, &confirm)
                .await
        });
        let discarded = discarded.await;
        let answer = Response {
            ok: discarded.success,
            error: discarded.error.clone(),
            worktree_discard_result: Some(discarded),
            ..Response::default()
        };
        let _ = conn.send(&answer).await;
    }

    pub async fn saved_worktrees(
        self: &Arc<Self>,
        main_repo: &str,
        access: &WorktreeAccess,
    ) -> Vec<SavedWorktree> {
        let rows = match access.profile.as_str() {
            "" => {
                self.store
                    .across_profiles(
                        "unscoped worktree list reads saved checkouts across all profiles",
                    )
                    .saved_checkouts(main_repo)
                    .await
            }
            profile => {
                let store = self.store.for_profile(profile);
                store.saved_checkouts(main_repo).await
            }
        };
        let rows = rows.unwrap_or_else(|err| {
            self.logf(&format!(
                "worktree list: reading saved checkouts failed: {err}"
            ));
            Vec::new()
        });
        let mut shown = Vec::with_capacity(rows.len());
        for row in rows {
            let owned = access.owns(self, &row).await;
            if !access.profile.is_empty() && !owned {
                continue;
            }
            let recovery = match owned {
                true => Some(self.saved_worktree_recovery(&row).await),
                false => None,
            };
            shown.push(SavedWorktree {
                branch: row.branch,
                generation: row.generation,
                main_repo: row.main_repo,
                path: row.path,
                phase: SavedWorktreePhase::from_wire(row.phase),
                recovery,
                saved_at: rfc3339(row.created_at.unwrap_or_else(zero_time)),
            });
        }
        shown
    }

    async fn saved_worktree_recovery(&self, row: &SavedCheckout) -> WorktreeRecovery {
        let checkouts = &self.repositories.checkouts;
        let mut recovery = WorktreeRecovery {
            failure: Some(row.failure.clone()).filter(|failure| !failure.is_empty()),
            ..WorktreeRecovery::default()
        };
        let both = || {
            vec![
                WorktreeRecoveryAction::Restore,
                WorktreeRecoveryAction::Discard,
            ]
        };
        let (path, branch) = (&row.path, &row.branch);
        if checkouts.holds_leftover(&row.generation) {
            recovery.problem =
                Some("attn is still settling what the last daemon left of it".into());
        } else if row.phase == SAVED_CHECKOUT_SAVING {
            recovery.actions = vec![WorktreeRecoveryAction::FinishRemoval];
            recovery.problem =
                Some("removing it stopped partway; delete it again to finish".into());
        } else if row.phase == SAVED_CHECKOUT_RESTORING {
            if checkouts.covering_restore(path).await.is_none() {
                recovery.actions = both();
                recovery.problem = Some(format!(
                    "putting it back stopped partway: free {path} and branch {branch}, then restore it, or discard the save to keep what is there"
                ));
            }
        } else {
            recovery.actions = both();
            let rows = self.store.worktrees_of_repo(&row.main_repo).await;
            let mut rows = rows.into_iter();
            let occupant = rows.find(|wt| wt.branch == *branch && wt.path != *path && !wt.prunable);
            if let Some(occupant) = occupant {
                recovery.problem = Some(format!(
                    "branch {branch} is checked out at {}",
                    occupant.path
                ));
                recovery.occupied_by = Some(occupant.path);
            }
        }
        recovery
    }

    /// Where the branch of the save is checked out now.
    pub async fn checkout_of_branch(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
    ) -> Result<Option<String>> {
        let git = &self.repositories.git;
        let live = git.run(ctx, REOPEN, |ctx, client| async move {
            client.observe_live_worktrees(&ctx, &row.main_repo).await
        });
        let mut live = live.await?.into_iter();
        let occupant = live.find(|entry| entry.branch == row.branch && entry.path != row.path);
        Ok(occupant.map(|entry| entry.path))
    }

    pub async fn restore_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        access: &WorktreeAccess,
        path: &str,
        generation: &str,
    ) -> WorktreeRestoreResult {
        let path = canonical(path).await;
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance.protect_from_automatic_cleanup(ctx).await;
        let restored = self
            .try_restore(&protection, access, &path, generation)
            .await;
        let mut result = WorktreeRestoreResult {
            success: restored.is_ok(),
            path,
            ..WorktreeRestoreResult::default()
        };
        if let Err(refusal) = restored {
            result.error = Some(refusal.why);
            result.reason_kind = Some(refusal.kind.into());
            result.occupied_by = refusal.occupied_by;
        }
        result
    }

    async fn try_restore(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        access: &WorktreeAccess,
        path: &str,
        generation: &str,
    ) -> std::result::Result<(), Refusal> {
        let ctx = protection.ctx();
        let checkouts = &self.repositories.checkouts;
        let key = self.checkout_key_for_path(path).await;
        let lease = checkouts.acquire_exclusive(ctx, key, LeaseKind::Restoring);
        let mut lease = lease.await.map_err(failed)?;
        let unread = |err: &dyn std::fmt::Display| {
            format!("reading the saved worktrees at {path} failed: {err}")
        };
        let none = format!("attn holds no saved worktree at {path}");
        let row = loop {
            let rows = self.saved_checkouts_at("", path).await;
            let mut rows = rows.map_err(|err| failed(unread(&err)))?;
            let Some(last) = rows.last() else {
                return refused("not_found", none);
            };
            let mut chosen = last.clone();
            if !generation.is_empty() {
                let Some(row) = rows.into_iter().find(|row| row.generation == generation) else {
                    let why = format!("attn holds no saved worktree {generation} at {path}");
                    return refused("not_found", why);
                };
                chosen = row;
            } else {
                rows.sort_by(|a, b| a.branch.cmp(&b.branch));
                rows.dedup_by(|a, b| a.branch == b.branch);
                if rows.len() > 1 {
                    let count = rows.len();
                    let why = format!(
                        "{count} saved worktrees of different branches name {path}; choose one with --generation, or reopen the session of the one you want"
                    );
                    return refused("conflict", why);
                }
            }
            let covered = CheckoutKey::of(path, &chosen.main_repo, &chosen.branch);
            if !lease.expand(ctx, covered).await.map_err(failed)? {
                break chosen;
            }
        };
        if !access.owns(self, &row).await {
            let why = format!("only the profile that {path} was saved for can restore it");
            return refused(UNAUTHORIZED, why);
        }
        let ready = self.prepare_restore_path_claimed(path).await;
        match ready.map_err(failed)? {
            SavedReturn::Pending(why) => return refused("pending", why),
            SavedReturn::Refused(why) => return refused("conflict", why),
            SavedReturn::Nothing | SavedReturn::Saved(_) => {}
        }
        let back = self
            .saved_return_of_claimed(&row, !generation.is_empty())
            .await;
        let row = match back.map_err(|err| failed(unread(&err)))? {
            SavedReturn::Saved(row) => row,
            SavedReturn::Pending(why) => return refused("pending", why),
            SavedReturn::Refused(why) => return refused("conflict", why),
            SavedReturn::Nothing => return refused("not_found", none),
        };
        let (branch, held) = (&row.branch, &row.git_ref);
        let occupant = self.checkout_of_branch(ctx, &row).await.map_err(|err| {
            failed(format!(
                "reading where branch {branch} is checked out failed: {err}"
            ))
        })?;
        if let Some(occupant) = occupant {
            return Err(Refusal {
                kind: "occupied",
                why: format!(
                    "branch {branch} is checked out at {occupant}; open that checkout, or free the branch there and restore again; the saved work stays at {held}"
                ),
                occupied_by: Some(occupant),
                loss: None,
            });
        }
        let moved = self.check_saved_tip(ctx, &row).await;
        let moved =
            moved.map_err(|err| failed(format!("inspecting branch {branch} failed: {err}")))?;
        if let Some(moved) = moved {
            return refused("conflict", moved);
        }
        if !Verdict::local(&LocalPath::here(path)).await.missing() {
            let why = format!("{path} is taken, so the saved worktree stays saved");
            return refused("failed", why);
        }
        let restored = self.restore_saved_checkout(protection, &row, &lease).await;
        restored.map_err(failed)
    }

    /// Drops what attn saved of a worktree, once the asker approved that loss by its token.
    pub async fn discard_saved_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        access: &WorktreeAccess,
        path: &str,
        generation: &str,
        confirm: &str,
    ) -> WorktreeDiscardResult {
        let path = canonical(path).await;
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance.protect_from_automatic_cleanup(ctx).await;
        let discarded = self
            .try_discard(protection.ctx(), access, &path, generation, confirm)
            .await;
        let mut result = WorktreeDiscardResult {
            success: discarded.is_ok(),
            path,
            ..WorktreeDiscardResult::default()
        };
        if let Err(refusal) = discarded {
            result.error = Some(refusal.why);
            result.reason_kind = Some(refusal.kind.into());
            result.loss = refusal.loss.map(|loss| *loss);
        }
        result
    }

    async fn try_discard(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        access: &WorktreeAccess,
        path: &str,
        generation: &str,
        confirm: &str,
    ) -> std::result::Result<(), Refusal> {
        let checkouts = &self.repositories.checkouts;
        let key = self.checkout_key_for_path(path).await;
        let lease = checkouts.acquire_exclusive(ctx, key, LeaseKind::Discarding);
        let mut lease = lease.await.map_err(failed)?;
        let row = loop {
            let rows = self.saved_checkouts_at("", path).await.map_err(|err| {
                failed(format!(
                    "reading the saved worktrees at {path} failed: {err}"
                ))
            })?;
            if generation.is_empty() && rows.len() > 1 {
                let count = rows.len();
                let why = format!(
                    "{count} saved worktrees name {path}; choose one with --generation, or reopen the session of the one to keep first"
                );
                return refused("conflict", why);
            }
            let named = match rows.is_empty() || generation.is_empty() {
                true => String::new(),
                false => format!("{generation} "),
            };
            let mut rows = rows.into_iter();
            let row = rows.find(|row| generation.is_empty() || row.generation == generation);
            let Some(row) = row else {
                let why = format!("attn holds no saved worktree {named}at {path}");
                return refused("not_found", why);
            };
            let covered = CheckoutKey::of(path, &row.main_repo, &row.branch);
            if !lease.expand(ctx, covered).await.map_err(failed)? {
                break row;
            }
        };
        if !access.owns(self, &row).await {
            let why = format!(
                "only the profile that {path} was saved for can discard what attn saved of it"
            );
            return refused(UNAUTHORIZED, why);
        }
        if checkouts.holds_leftover(&row.generation) {
            let why = format!(
                "attn is still settling what the last daemon left of {path}; try again shortly"
            );
            return refused("pending", why);
        }
        if row.phase == SAVED_CHECKOUT_SAVING {
            let why = format!(
                "removing {path} stopped partway; delete it again to finish, then discard it"
            );
            return refused("conflict", why);
        }
        let (git, repo, saved) = (&self.repositories.git, &row.main_repo, &in_git(&row));
        let loss = git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move { client.saved_checkout_loss(&ctx, repo, saved).await },
        );
        let loss = loss
            .await
            .map_err(|err| failed(format!("reading what attn saved of {path} failed: {err}")))?;
        if confirm != loss.token {
            let why = match confirm {
                "" => format!(
                    "discarding {path} loses what only its save holds; approve that loss to discard it"
                ),
                _ => format!(
                    "what discarding {path} loses is not what you approved; review it again"
                ),
            };
            return Err(Refusal {
                kind: "needs_consent",
                why,
                occupied_by: None,
                loss: Some(Box::new(loss_preview(&loss))),
            });
        }
        if loss.held {
            let key = CheckoutKey::of(&row.path, repo, &row.branch);
            let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
            let ctx = &ctx.without_cancel();
            let released = checkout_mutation(
                git,
                ctx,
                Some(&lease),
                &key,
                task,
                |ctx, client| async move { client.release_saved_checkout(&ctx, repo, saved).await },
            );
            let held = &row.git_ref;
            let released = released.await;
            released.map_err(|err| failed(format!("releasing {held} failed: {err}")))?;
        }
        let forgotten = self.store.forget_saved_checkout(&row.generation).await;
        forgotten.map_err(|err| {
            failed(format!(
                "forgetting the saved worktree at {path} failed: {err}"
            ))
        })
    }
}
