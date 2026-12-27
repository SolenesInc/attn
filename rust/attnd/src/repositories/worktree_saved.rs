//! Saves a checkout in its repository's git before its folder goes, and puts it back.

use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_git::checkout_coordinator::{
    CheckoutKey, CheckoutLease, canonical, checkout_mutation, path_at_or_below, unfinished,
};
use attn_git::failure::DeleteFailure;
use attn_git::git::{ChangedWork, SavedCheckout as InGit, Vouched};
use attn_git::git_executor::{GitLane, GitTask, GitTaskKind};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_git::{Error, Result, disk};
use attn_rt::{CancelCtx, files, pausepoint};
use attn_store::{
    PluginSetup, SAVED_CHECKOUT_RESTORING, SAVED_CHECKOUT_SAVED, SAVED_CHECKOUT_SAVING,
    SavedCheckout, StoreError, WORKTREE_SWEEP_KEPT_DIRTY, WORKTREE_SWEEP_KEPT_UNSAVEABLE, Worktree,
};
use bstr::BString;
use uuid::Uuid;

use super::worktree::DeleteOptions;
use super::worktree_recovery::WorktreeAccess;
use super::worktree_removal_preview::{Volumes, local_processes, unfinished_changes_overflow};
use super::worktree_surface::normalized;
use super::worktree_unrecoverable::observing;
use crate::daemon::{Daemon, Features, Step};
use crate::pausepoints::{
    SAVED_CHECKOUT_BEGUN, SAVED_CHECKOUT_PUTTING_BACK, SAVED_CHECKOUT_RECORDED,
    SAVED_CHECKOUT_RELEASED, SAVED_CHECKOUT_REMOVED, SAVED_CHECKOUT_RESTORED,
    SAVED_CHECKOUT_RESTORING as RESTORING_POINT, SAVED_CHECKOUTS_SETTLED,
};

const REF_PREFIX: &str = "refs/attn/worktrees/";

pub fn register(f: &mut Features) {
    f.step(Step::ClaimLeftoverSaves, |d, _| async move {
        let rows = d.claim_leftover_saves().await;
        *d.repositories.leftover_saves.lock() = rows;
        Ok(())
    });
    f.step(Step::SettleLeftoverSaves, |d, _| async move {
        let rows = std::mem::take(&mut *d.repositories.leftover_saves.lock());
        d.settle_leftover_saves(rows).await;
        Ok(())
    });
}

/// A checkout that stays, because removing it could lose work or disturb someone.
#[derive(Debug, Clone)]
pub struct KeptCheckout {
    pub path: String,
    pub why: String,
    pub kind: DeleteFailure,
    /// The unfinished changes that the user can approve to be saved.
    pub unsaved: Option<Box<ChangedWork>>,
}

impl KeptCheckout {
    pub fn sweep_status(&self) -> &'static str {
        match self.kind {
            DeleteFailure::DirtyWorktree => WORKTREE_SWEEP_KEPT_DIRTY,
            _ => WORKTREE_SWEEP_KEPT_UNSAVEABLE,
        }
    }
}

#[derive(Debug, Clone)]
pub enum RemovalFailure {
    Kept(KeptCheckout),
    /// A plugin's own removal failed.
    Provider(Error),
    Failed(Error),
}

impl std::fmt::Display for RemovalFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RemovalFailure::Kept(kept) => write!(f, "kept {}: {}", kept.path, kept.why),
            RemovalFailure::Provider(err) | RemovalFailure::Failed(err) => err.fmt(f),
        }
    }
}

impl From<Error> for RemovalFailure {
    fn from(err: Error) -> RemovalFailure {
        RemovalFailure::Failed(err)
    }
}

impl RemovalFailure {
    pub fn into_error(self) -> Error {
        match self {
            RemovalFailure::Provider(err) | RemovalFailure::Failed(err) => err,
            kept => Error::new(kept.to_string()),
        }
    }
}

pub type Removal<T> = std::result::Result<T, RemovalFailure>;

fn kept_as(
    path: &str,
    kind: DeleteFailure,
    why: impl Into<String>,
    unsaved: Option<Box<ChangedWork>>,
) -> RemovalFailure {
    RemovalFailure::Kept(KeptCheckout {
        path: path.into(),
        why: why.into(),
        kind,
        unsaved,
    })
}

pub fn kept(path: &str, why: impl Into<String>) -> RemovalFailure {
    kept_as(path, DeleteFailure::Kept, why, None)
}

fn dirty(path: &str, why: impl Into<String>, unsaved: Option<Box<ChangedWork>>) -> RemovalFailure {
    kept_as(path, DeleteFailure::DirtyWorktree, why, unsaved)
}

fn stored(context: String) -> impl FnOnce(StoreError) -> Error {
    move |err| Error::new(format!("{context}: {err}"))
}

fn key_of(row: &SavedCheckout) -> CheckoutKey {
    CheckoutKey::of(&row.path, &row.main_repo, &row.branch)
}

async fn missing(path: &str) -> bool {
    let path = path.to_string();
    let looked = files::outside(move |fs| disk::lstat(fs, path)).await;
    looked.is_err_and(|err| err.not_found())
}

pub fn vouched_entries(setups: &[PluginSetup]) -> Vec<Vouched> {
    let entries = setups.iter().flat_map(|setup| &setup.rebuildable);
    let entries = entries.map(|entry| Vouched {
        path: entry.path.clone(),
        from: entry.from.clone(),
    });
    entries.collect()
}

pub fn in_git(row: &SavedCheckout) -> InGit {
    InGit {
        reference: row.git_ref.clone(),
        commit: row.commit.clone(),
        path: row.path.clone(),
        git_dir: row.git_dir.clone(),
        branch: row.branch.clone(),
        head: row.head.clone(),
        ignored: row
            .ignored
            .iter()
            .map(|path| path.as_str().into())
            .collect(),
        vouched: vouched_entries(&row.setup),
        ..InGit::default()
    }
}

/// What an earlier save of a checkout asks for before a new one.
enum Earlier {
    Settled,
    /// The lease was given up meanwhile, so everything checked before counts for nothing.
    Waited,
    /// Its folder is gone, and only the end of its removal is missing.
    Interrupted(Box<SavedCheckout>),
}

/// What attn holds for a checkout that is to come back.
#[derive(Debug, Clone, Default)]
pub enum SavedReturn {
    #[default]
    Nothing,
    Saved(Box<SavedCheckout>),
    Refused(String),
    Pending(String),
}

fn still_settling(path: &str) -> String {
    format!("attn is still settling what the last daemon left of {path}; try again shortly")
}

fn short_commit(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

pub fn interrupted_removal() -> DeleteOptions {
    DeleteOptions {
        action: "deleted".into(),
        reason: "finishing an interrupted removal".into(),
        ..DeleteOptions::default()
    }
}

struct OnDisk {
    changed: usize,
    ignored: Vec<BString>,
    tip: String,
}

impl Daemon {
    /// Runs what changes the checkout in git, which only the lease that covers it allows.
    async fn change_checkout<T, F: Future<Output = Result<T>> + Send>(
        &self,
        ctx: &CancelCtx,
        lease: &CheckoutLease,
        key: &CheckoutKey,
        run: impl FnOnce(CancelCtx, attn_git::git::Client) -> F,
    ) -> Result<T> {
        let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
        checkout_mutation(&self.repositories.git, ctx, Some(lease), key, task, run).await
    }

    /// Why sessions keep the worktree. Only the home knows them, also while it is held or has yielded. An outpost has a
    /// copy that can be old, and its home has checked already.
    pub async fn kept_by_sessions(
        &self,
        path: &str,
        opts: &DeleteOptions,
    ) -> Option<(DeleteFailure, String)> {
        match self.enrollment_status().is_home() {
            true => self.worktree_in_use("", path, opts).await,
            false => None,
        }
    }

    async fn refuse_working_sessions(&self, path: &str, opts: &DeleteOptions) -> Removal<()> {
        match self.kept_by_sessions(path, opts).await {
            Some((kind, why)) => Err(kept_as(path, kind, why, None)),
            None => Ok(()),
        }
    }

    /// Saves the checkout and removes its folder. Every check is made again after each wait for another lease.
    pub async fn save_and_remove_checkout(
        self: &Arc<Self>,
        protection: &dyn CleanupProtection,
        wt: &mut Worktree,
        opts: &DeleteOptions,
        mut lease: CheckoutLease,
    ) -> Removal<()> {
        let ctx = protection.ctx();
        let git = &self.repositories.git;
        let path = &wt.path.clone()[..];
        let mut on_disk = loop {
            match self.settle_earlier_saves(ctx, wt, &mut lease).await? {
                Earlier::Settled => {}
                Earlier::Waited => {
                    self.refuse_working_sessions(path, opts).await?;
                    continue;
                }
                Earlier::Interrupted(row) => {
                    return self.finish_interrupted_removal(ctx, wt, &row, lease).await;
                }
            }
            if missing(path).await {
                return self.forget_missing_worktree(ctx, wt, opts, lease).await;
            }
            let read = git.run(
                ctx,
                observing(GitLane::Interactive),
                |ctx, client| async move {
                    let held = client.unsaved_files(&ctx, path).await?;
                    let tip = client.head_commit(&ctx, path).await?;
                    let on_disk = OnDisk {
                        changed: held.changed,
                        ignored: held.ignored.kept,
                        tip,
                    };
                    Ok((on_disk, client.checked_out_branch(&ctx, path).await?))
                },
            );
            let (on_disk, branch) = read
                .await
                .map_err(|err| err.within(&format!("kept {path}: reading what it holds failed")))?;
            if branch.is_empty() {
                let why = "it is on no branch, so nothing could bring it back";
                return Err(kept(path, why));
            }
            wt.branch = branch;
            let covered = lease.expand(ctx, CheckoutKey::of(path, &wt.main_repo, &wt.branch));
            let waited = covered
                .await
                .map_err(|err| err.within(&format!("kept {path}")))?;
            if !waited {
                break on_disk;
            }
            self.refuse_working_sessions(path, opts).await?;
        };
        let mut approved = opts.save_changes.clone();
        if on_disk.changed > 0 {
            approved = self
                .admit_unfinished_changes(protection, path, &approved, opts.save_unfinished)
                .await?;
            let read = git.run(
                ctx,
                observing(GitLane::Interactive),
                |ctx, client| async move { client.ignored_entries(&ctx, path).await },
            );
            let read = read
                .await
                .map_err(|err| err.within(&format!("kept {path}: reading what it holds failed")))?;
            on_disk.ignored = read.kept;
        }
        let plugins = self.setup_plugins_of(wt);
        let setup = self
            .capture_worktree_setup(ctx, wt, &plugins, &on_disk.tip)
            .await?;
        let keeping = |err: Error| err.within(&format!("kept {path}"));
        let rebuildable = self.rebuildable_paths(ctx, GitLane::Interactive, &wt.main_repo);
        let rebuildable = rebuildable.await.map_err(keeping)?;
        let vouched = vouched_entries(&setup);
        let lost = self.unrecoverable_in(
            ctx,
            GitLane::Interactive,
            wt,
            on_disk.ignored,
            vouched.clone(),
            &rebuildable,
        );
        if let Some(why) = lost.await.map_err(keeping)? {
            return Err(kept(path, why));
        }
        let plan = self
            .plan_worktree_removal(ctx, wt)
            .await
            .map_err(|err| err.within(&format!("worktree {path} was left in place")))?;
        self.clear_worktree_of_processes(ctx, path, opts.close_sessions, &lease)
            .await?;
        let access = WorktreeAccess::of(ctx, &opts.requester);
        let owner = access.owner(self, path).await.map_err(|err| {
            err.within(&format!(
                "kept {path}: reading which profiles worked in it failed"
            ))
        })?;
        let generation = Uuid::new_v4().to_string();
        let mut row = SavedCheckout {
            git_ref: format!("{REF_PREFIX}{generation}"),
            main_repo: wt.main_repo.clone(),
            path: path.into(),
            branch: wt.branch.clone(),
            plugins: plugins.stored(),
            generation,
            setup,
            owner,
            ..SavedCheckout::default()
        };
        let unrecorded = || format!("kept {path}: recording its saved generation failed");
        let begun = self
            .store
            .begin_saving_checkout(row.clone(), self.clock.wall());
        begun.await.map_err(stored(unrecorded()))?;
        crashpoint::at(SAVED_CHECKOUT_BEGUN).await;
        pausepoint::at(SAVED_CHECKOUT_BEGUN).await;
        let (key, reference) = (key_of(&row), &row.git_ref);
        let saved = self.change_checkout(ctx, &lease, &key, |ctx, client| async move {
            client.save_checkout(&ctx, path, reference, "").await
        });
        let mut saved = match saved.await {
            Ok(saved) => saved,
            Err(err) => {
                let _ = self.store.forget_saved_checkout(&row.generation).await;
                return Err(match err.refusal() {
                    Some(_) => kept(path, err.to_string()),
                    None => keeping(err).into(),
                });
            }
        };
        (saved.vouched, saved.rebuildable) = (vouched, rebuildable);
        if saved.branch != row.branch {
            self.release_unused_generation(ctx, &row, &saved, &lease)
                .await;
            let left = &row.branch;
            return Err(kept(
                path,
                format!("it left branch {left} while attn was saving it; delete it again"),
            ));
        }
        let verified = self.verify_captured_changes(protection, path, &approved, opts);
        if let Err(failed) = verified.await {
            self.release_unused_generation(ctx, &row, &saved, &lease)
                .await;
            return Err(failed);
        }
        row.commit = saved.commit.clone();
        row.head = saved.head.clone();
        row.git_dir = saved.git_dir.clone();
        row.ignored = saved.ignored.iter().map(|path| path.to_string()).collect();
        let recorded = self
            .store
            .record_saved_checkout(row.clone(), self.clock.wall());
        if let Err(err) = recorded.await {
            self.release_unused_generation(ctx, &row, &saved, &lease)
                .await;
            return Err(stored(unrecorded())(err).into());
        }
        crashpoint::at(SAVED_CHECKOUT_RECORDED).await;
        pausepoint::at(SAVED_CHECKOUT_RECORDED).await;
        let removing = &saved;
        let removed = self.change_checkout(ctx, &lease, &key, |ctx, client| async move {
            client.remove_saved_checkout(&ctx, removing).await
        });
        if let Err(err) = removed.await {
            if err.refusal().is_some() {
                self.release_unused_generation(ctx, &row, &saved, &lease)
                    .await;
                return Err(kept(path, err.to_string()));
            }
            let (failure, now) = (err.to_string(), self.clock.wall());
            let noted = self
                .store
                .note_saved_checkout_failure(&row.generation, &failure, now);
            let _ = noted.await;
            let why = format!("removing {path} stopped partway, and removing it again finishes");
            return Err(err.within(&why).into());
        }
        crashpoint::at(SAVED_CHECKOUT_REMOVED).await;
        self.mark_checkout_removed(&row).await.map_err(|err| {
            err.within(&format!(
                "worktree {path} was removed, but recording its saved generation failed"
            ))
        })?;
        self.finalize_deleted_worktree(ctx, wt, plan.seeds, opts, lease)
            .await?;
        Ok(())
    }

    async fn forget_missing_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        wt: &Worktree,
        opts: &DeleteOptions,
        lease: CheckoutLease,
    ) -> Removal<()> {
        let (path, repo) = (&wt.path[..], &wt.main_repo[..]);
        let looked = repo.to_string();
        let looked = files::outside(move |fs| disk::stat(fs, looked)).await;
        if !looked.is_err_and(|err| err.not_found()) {
            let key = CheckoutKey::at(path);
            let forgotten = self.change_checkout(ctx, &lease, &key, |ctx, client| async move {
                let listed = client.observe_worktrees(&ctx, repo).await?;
                if !listed.iter().any(|entry| entry.path == path) {
                    return Ok(());
                }
                client.forget_missing_worktree(&ctx, repo, path).await
            });
            forgotten
                .await
                .map_err(|err| err.within(&format!("dropping missing worktree {path} failed")))?;
        }
        let plan = self
            .plan_worktree_removal(ctx, wt)
            .await
            .map_err(|err| err.within(&format!("dropping missing worktree {path}")))?;
        self.finalize_deleted_worktree(ctx, wt, plan.seeds, opts, lease)
            .await?;
        Ok(())
    }

    /// Whether what git holds now is what the user, or the sweep, agreed to save.
    async fn verify_captured_changes(
        &self,
        protection: &dyn CleanupProtection,
        path: &str,
        approved: &str,
        opts: &DeleteOptions,
    ) -> Removal<()> {
        let admitted =
            || self.admit_unfinished_changes(protection, path, approved, opts.save_unfinished);
        if !approved.is_empty() {
            return admitted().await.map(drop);
        }
        let git = &self.repositories.git;
        let task = observing(GitLane::Interactive);
        let held = git.run(protection.ctx(), task, |ctx, client| async move {
            client.unsaved_files(&ctx, path).await
        });
        let held = held.await.map_err(|err| {
            err.within(&format!("kept {path}: verifying its saved snapshot failed"))
        })?;
        if held.changed == 0 {
            return Ok(());
        }
        match admitted().await {
            Err(RemovalFailure::Kept(KeptCheckout {
                unsaved: Some(work),
                ..
            })) if work.files.is_empty() => {}
            Err(failed) => return Err(failed),
            Ok(_) => {}
        }
        let why = "it changed while attn was saving it; delete it again";
        Err(dirty(path, why, None))
    }

    /// The token of the unfinished changes that may be saved.
    async fn admit_unfinished_changes(
        &self,
        protection: &dyn CleanupProtection,
        path: &str,
        approved: &str,
        save_unfinished: bool,
    ) -> Removal<String> {
        let (ctx, automatic) = (protection.ctx(), protection.automatic());
        if automatic && !save_unfinished {
            let why = "it has unfinished changes; commit or stash them, then delete it";
            return Err(dirty(path, why, None));
        }
        let git = &self.repositories.git;
        let work = git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move { client.changed_work(&ctx, path).await },
        );
        let work = work.await.map_err(|err| {
            err.within(&format!(
                "kept {path}: reading its unfinished changes failed"
            ))
        })?;
        if automatic && approved.is_empty() {
            let vitals = self.machine_vitals(ctx, &[path.to_string()]).await;
            let disks = vitals.map(|vitals| vitals.disks).unwrap_or_default();
            return match unfinished_changes_overflow(&work, Volumes::read(&disks).free_at(path)) {
                Some(why) => Err(dirty(path, why, None)),
                None => Ok(work.token),
            };
        }
        if approved == work.token && !approved.is_empty() {
            return Ok(work.token);
        }
        if automatic {
            let why = "its unfinished changes changed while attn was saving it; the next pass decides again";
            return Err(dirty(path, why, None));
        }
        let why = if approved.is_empty() {
            let files = match work.files.len() {
                1 => "1 file".into(),
                count => format!("{count} files"),
            };
            format!(
                "it has unfinished changes in {files}; commit or stash them, or save them to local Git with the delete"
            )
        } else {
            "its unfinished changes are not the ones you approved; review them again".into()
        };
        Err(dirty(path, why, Some(Box::new(work))))
    }

    async fn clear_worktree_of_processes(
        &self,
        ctx: &CancelCtx,
        path: &str,
        closing_sessions: bool,
        lease: &CheckoutLease,
    ) -> Removal<()> {
        let processes = match local_processes().await {
            Ok(processes) => processes,
            Err(_) if closing_sessions => return Ok(()),
            Err(err) => {
                let why = format!("the processes working in it could not be read: {err}");
                return Err(kept(path, why));
            }
        };
        let root = normalized(path).await;
        let mut watched = false;
        for process in processes.iter().filter(|of| of.works_inside(&root)) {
            if process.git_file_watcher {
                watched = true;
            } else if !closing_sessions {
                let (name, pid) = (&process.name, process.pid);
                let why = format!("{name} (pid {pid}) works inside it; stop it first");
                return Err(kept(path, why));
            }
        }
        if !watched {
            return Ok(());
        }
        let key = CheckoutKey::at(path);
        let stopped = self.change_checkout(ctx, lease, &key, |ctx, client| async move {
            client.stop_file_watcher(&ctx, path).await
        });
        stopped.await.map_err(|err| {
            kept(
                path,
                format!("stopping git's file watcher in it failed: {err}"),
            )
        })
    }

    async fn settle_earlier_saves(
        &self,
        ctx: &CancelCtx,
        wt: &Worktree,
        lease: &mut CheckoutLease,
    ) -> Removal<Earlier> {
        let path = &wt.path[..];
        let rows = self.saved_checkouts_at(&wt.main_repo, path).await;
        let rows = rows.map_err(stored(format!(
            "kept {path}: reading its saved generations failed"
        )))?;
        let missing = missing(path).await;
        let mut held = None;
        for row in rows {
            if self.repositories.checkouts.holds_leftover(&row.generation) {
                let why =
                    "attn is still settling what the last daemon left of it; try again shortly";
                return Err(kept(path, why));
            }
            if row.phase != SAVED_CHECKOUT_SAVING {
                held = Some(row.git_ref);
                continue;
            }
            let waited = lease.expand(ctx, key_of(&row)).await;
            if waited.map_err(|err| err.within(&format!("kept {path}")))? {
                return Ok(Earlier::Waited);
            }
            if row.commit.is_empty() {
                self.forget_unrecorded_save(ctx, &row, lease).await?;
            } else if missing {
                return Ok(Earlier::Interrupted(Box::new(row)));
            } else {
                self.release_unused_generation(ctx, &row, &in_git(&row), lease)
                    .await;
            }
        }
        match held {
            Some(held) if missing => {
                let why = format!("attn still holds saved work for it at {held}");
                Err(kept(path, why))
            }
            _ => Ok(Earlier::Settled),
        }
    }

    async fn mark_checkout_removed(&self, row: &SavedCheckout) -> Result<()> {
        let now = self.clock.wall();
        let marked = self.store.mark_saved_checkout_removed(&row.generation, now);
        let superseded = marked.await.map_err(|err| Error::new(err.to_string()))?;
        for older in superseded {
            self.logf(&format!(
                "worktree {}: a newer save of branch {} supersedes {older}, which stays in the repository",
                row.path, row.branch
            ));
        }
        Ok(())
    }

    /// A checkout that did not come back whole is the user's to delete.
    pub async fn require_restored_checkout(&self, wt: &Worktree) -> Removal<()> {
        let path = &wt.path;
        let rows = self.saved_checkouts_at(&wt.main_repo, path).await;
        let rows = rows.map_err(stored(format!("read the saved checkouts of {path}")))?;
        if (rows.iter()).any(|row| row.phase == SAVED_CHECKOUT_RESTORING) {
            let why = "putting it back stopped partway, so it is yours to delete";
            return Err(kept(path, why));
        }
        Ok(())
    }

    /// Whether work may start in the folder. One that attn puts back now is let through.
    pub async fn require_finished_checkout(&self, path: &str) -> Result<()> {
        self.check_finished_checkout(path, true).await
    }

    /// The same for whoever holds a lease of the checkout.
    pub async fn require_finished_checkout_claimed(&self, path: &str) -> Result<()> {
        self.check_finished_checkout(path, false).await
    }

    async fn check_finished_checkout(&self, path: &str, allow_in_flight: bool) -> Result<()> {
        let cwd = canonical(path).await;
        let checkouts = &self.repositories.checkouts;
        let unremoved = |root: &str| {
            Err(unfinished(format!(
                "removing {root} has not finished; if no delete is still running, delete the worktree again to finish it"
            )))
        };
        if allow_in_flight {
            let key = self
                .shared_checkout_key(&CancelCtx::background(), &cwd)
                .await;
            if let Some(root) = checkouts.covering_removing(key.clone()).await {
                return unremoved(&root);
            }
            if let Some(root) = checkouts.covering_settling(key).await {
                return Err(unfinished(still_settling(&root)));
            }
        }
        let rows = self.store.unsettled_saved_checkouts().await;
        for row in rows.map_err(stored("read unfinished saved checkouts".into()))? {
            if !path_at_or_below(&cwd, &canonical(&row.path).await) {
                continue;
            }
            if checkouts.holds_leftover(&row.generation) {
                return Err(unfinished(still_settling(&row.path)));
            }
            if missing(&row.path).await {
                continue;
            }
            if row.phase != SAVED_CHECKOUT_RESTORING {
                return unremoved(&row.path);
            }
            if allow_in_flight && checkouts.covering_restore(&row.path).await.is_some() {
                continue;
            }
            let (path, branch, held) = (&row.path, &row.branch, &row.git_ref);
            return Err(unfinished(format!(
                "putting {path} back stopped partway: free it and branch {branch}, then run attn worktree restore {path}, or keep what is there with attn worktree discard {path}; its saved work is at {held}"
            )));
        }
        Ok(())
    }

    async fn finish_interrupted_removal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        wt: &Worktree,
        row: &SavedCheckout,
        lease: CheckoutLease,
    ) -> Removal<()> {
        let path = &wt.path;
        let failed = |err: Error| err.within(&format!("finishing the removal of {path} failed"));
        let mut saved = in_git(row);
        let rebuildable = self.rebuildable_paths(ctx, GitLane::Interactive, &row.main_repo);
        saved.rebuildable = rebuildable.await.map_err(failed)?;
        let removing = &saved;
        let key = key_of(row);
        let removed = self.change_checkout(ctx, &lease, &key, |ctx, client| async move {
            client.remove_saved_checkout(&ctx, removing).await
        });
        if let Err(err) = removed.await {
            if err.refusal().is_some() {
                self.release_unused_generation(ctx, row, &saved, &lease)
                    .await;
                return Err(kept(path, err.to_string()));
            }
            return Err(failed(err).into());
        }
        self.mark_checkout_removed(row).await?;
        self.repositories
            .checkouts
            .leftover_settled(&row.generation);
        let plan = self.plan_worktree_removal(ctx, wt);
        let plan = plan.await.unwrap_or_else(|err| {
            self.logf(&format!(
                "worktree {path}: finishing its removal without noting its seeds: {err}"
            ));
            Default::default()
        });
        self.finalize_deleted_worktree(ctx, wt, plan.seeds, &interrupted_removal(), lease)
            .await?;
        Ok(())
    }

    async fn forget_unrecorded_save(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
        lease: &CheckoutLease,
    ) -> Result<()> {
        let ctx = &ctx.without_cancel();
        let repo = row.main_repo.clone();
        let repo = files::outside(move |fs| disk::stat(fs, repo)).await;
        if !row.git_ref.is_empty() && !repo.is_err_and(|err| err.not_found()) {
            let (repo, reference) = (&row.main_repo, &row.git_ref);
            let key = key_of(row);
            let released = self.change_checkout(ctx, lease, &key, |ctx, client| async move {
                let commit = client.saved_ref_commit(&ctx, repo, reference).await?;
                if commit.is_empty() {
                    return Ok(());
                }
                let saved = InGit {
                    reference: reference.clone(),
                    commit,
                    ..InGit::default()
                };
                client.release_saved_checkout(&ctx, repo, &saved).await
            });
            released.await?;
        }
        let forgotten = self.store.forget_saved_checkout(&row.generation).await;
        forgotten.map_err(|err| Error::new(err.to_string()))
    }

    /// The saves of the folder itself, and not those of its branch elsewhere.
    pub async fn saved_checkouts_at(
        &self,
        main_repo: &str,
        path: &str,
    ) -> std::result::Result<Vec<SavedCheckout>, StoreError> {
        let mut rows = self.store.saved_checkouts_for(main_repo, path, "").await?;
        rows.retain(|row| row.path == path);
        Ok(rows)
    }

    async fn release_unused_generation(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
        saved: &InGit,
        lease: &CheckoutLease,
    ) {
        let (path, reference) = (&row.path, &row.git_ref);
        let ctx = &ctx.without_cancel();
        let key = key_of(row);
        let released = self.change_checkout(ctx, lease, &key, |ctx, client| async move {
            client
                .release_saved_checkout(&ctx, &row.main_repo, saved)
                .await
        });
        if let Err(err) = released.await {
            let err = err.to_string();
            self.logf(&format!(
                "worktree {path}: kept, but releasing its unused saved generation {reference} failed: {err}"
            ));
            let now = self.clock.wall();
            let noted = self
                .store
                .note_saved_checkout_failure(&row.generation, &err, now);
            let _ = noted.await;
            return;
        }
        if let Err(err) = self.store.forget_saved_checkout(&row.generation).await {
            self.logf(&format!(
                "worktree {path}: forgetting its unused saved generation {reference}: {err}"
            ));
        }
    }

    /// What attn holds for a checkout that a session comes back to.
    pub async fn saved_return_for(
        &self,
        repo: &str,
        root: &str,
        branch: &str,
    ) -> Result<SavedReturn> {
        self.saved_return(repo, root, branch, true).await
    }

    /// The same for whoever holds a lease of the checkout.
    pub async fn saved_return_for_claimed(
        &self,
        repo: &str,
        root: &str,
        branch: &str,
    ) -> Result<SavedReturn> {
        self.saved_return(repo, root, branch, false).await
    }

    async fn saved_return(
        &self,
        repo: &str,
        root: &str,
        branch: &str,
        allow_in_flight: bool,
    ) -> Result<SavedReturn> {
        let rows = self.store.saved_checkouts_for(repo, root, branch).await;
        let mut rows = rows.map_err(|err| Error::new(err.to_string()))?;
        for row in rows.iter().filter(|row| row.path == root) {
            if self.repositories.checkouts.holds_leftover(&row.generation) {
                return Ok(SavedReturn::Pending(still_settling(root)));
            }
            if row.phase == SAVED_CHECKOUT_SAVING {
                return Ok(SavedReturn::Refused(unsaved(root)));
            }
        }
        let exact = |row: &SavedCheckout| row.path == root && row.branch == branch;
        if let Some(last) = rows.iter().rposition(exact) {
            rows = vec![rows.swap_remove(last)];
        }
        if rows.len() > 1 {
            return Ok(SavedReturn::Refused(format!(
                "{} saved generations name {root} or branch {branch}; reopen the session of the one to keep",
                rows.len()
            )));
        }
        match rows.pop() {
            None => Ok(SavedReturn::Nothing),
            Some(row) => Ok(self
                .saved_return_of(row, root, branch, allow_in_flight)
                .await),
        }
    }

    pub async fn saved_return_of_claimed(
        &self,
        chosen: &SavedCheckout,
        exact_generation: bool,
    ) -> Result<SavedReturn> {
        let (repo, path, branch) = (&chosen.main_repo, &chosen.path, &chosen.branch);
        if !exact_generation {
            return self.saved_return_for_claimed(repo, path, branch).await;
        }
        let rows = self.saved_checkouts_at(repo, path).await;
        let rows = rows.map_err(|err| Error::new(err.to_string()))?;
        let mut rows = rows.into_iter();
        match rows.find(|row| row.generation == chosen.generation) {
            None => Ok(SavedReturn::Nothing),
            Some(row) => Ok(self.saved_return_of(row, path, branch, false).await),
        }
    }

    async fn saved_return_of(
        &self,
        row: SavedCheckout,
        root: &str,
        branch: &str,
        allow_in_flight: bool,
    ) -> SavedReturn {
        let checkouts = &self.repositories.checkouts;
        if row.path != root {
            let path = &row.path;
            let why = format!("branch {branch} was saved from {path}, not {root}");
            return SavedReturn::Refused(why);
        }
        if row.branch != branch {
            let on = &row.branch;
            return SavedReturn::Refused(format!("{root} was saved on branch {on}, not {branch}"));
        }
        if checkouts.holds_leftover(&row.generation) {
            return SavedReturn::Pending(still_settling(root));
        }
        if row.phase == SAVED_CHECKOUT_SAVING {
            return SavedReturn::Refused(unsaved(root));
        }
        if row.phase != SAVED_CHECKOUT_RESTORING {
            return SavedReturn::Saved(Box::new(row));
        }
        if allow_in_flight && checkouts.covering_restore(&row.path).await.is_some() {
            return SavedReturn::Pending(format!("attn is putting {root} back now"));
        }
        SavedReturn::Refused(format!(
            "putting {root} back stopped partway: free it and branch {branch}, then run attn worktree restore {root}, or keep what is there with attn worktree discard {root}"
        ))
    }

    /// Clears what an earlier restore left behind. Answers with why the path cannot be used yet, when it cannot.
    pub async fn prepare_restore_path_claimed(&self, path: &str) -> Result<SavedReturn> {
        let rows = self.saved_checkouts_at("", path).await;
        let rows = rows.map_err(stored(format!(
            "reading the saved worktrees at {path} failed"
        )))?;
        for row in &rows {
            if self.repositories.checkouts.holds_leftover(&row.generation) {
                return Ok(SavedReturn::Pending(still_settling(path)));
            }
            if row.phase == SAVED_CHECKOUT_SAVING {
                return Ok(SavedReturn::Refused(unsaved(path)));
            }
        }
        if attn_git::checkout::Verdict::local(path).await.missing() {
            for row in rows {
                if row.phase == SAVED_CHECKOUT_RESTORING {
                    let failed = format!("recording {path} as saved again failed");
                    self.back_to_saved(&row, "").await.map_err(stored(failed))?;
                }
            }
        }
        Ok(SavedReturn::Nothing)
    }

    async fn back_to_saved(
        &self,
        row: &SavedCheckout,
        failure: &str,
    ) -> std::result::Result<bool, StoreError> {
        let (from, to) = (SAVED_CHECKOUT_RESTORING, SAVED_CHECKOUT_SAVED);
        let now = self.clock.wall();
        self.store
            .move_saved_checkout(&row.generation, from, to, failure, now)
            .await
    }

    /// Why the save no longer fits its branch, if it does not.
    pub async fn check_saved_tip(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
    ) -> Result<Option<String>> {
        let (path, branch, reference) = (&row.path, &row.branch, &row.git_ref);
        let git = &self.repositories.git;
        let read = git.run(ctx, REOPEN, |ctx, client| async move {
            let named = format!("refs/heads/{branch}");
            let tip = client.resolve_commit(&ctx, &row.main_repo, &named).await?;
            let held = client.saved_ref_commit(&ctx, &row.main_repo, reference);
            Ok((tip, held.await?))
        });
        let (tip, snapshot) = read.await?;
        if snapshot != row.commit {
            return Ok(Some(format!(
                "the snapshot attn saved of {path} at {reference} is missing; attn worktree discard {path} forgets it"
            )));
        }
        Ok((tip != row.head).then(|| {
            format!(
                "branch {branch} moved from {} to {} since {path} was saved; the saved work stays at {reference} until attn worktree discard {path} drops it",
                short_commit(&row.head),
                short_commit(&tip)
            )
        }))
    }

    /// Puts the checkout back. Once it is begun, the end of the protection's context does not stop it.
    pub async fn restore_saved_checkout(
        &self,
        protection: &ForegroundProtection,
        row: &SavedCheckout,
        lease: &CheckoutLease,
    ) -> Result<()> {
        let (path, generation) = (&row.path, &row.generation);
        let (from, to) = (SAVED_CHECKOUT_SAVED, SAVED_CHECKOUT_RESTORING);
        let now = self.clock.wall();
        let moved = self
            .store
            .move_saved_checkout(generation, from, to, "", now);
        if !moved.await.map_err(|err| Error::new(err.to_string()))? {
            return Err(Error::new(format!("{path} is already being put back")));
        }
        let ctx = &protection.ctx().without_cancel();
        crashpoint::at(RESTORING_POINT).await;
        pausepoint::at(SAVED_CHECKOUT_PUTTING_BACK).await;
        let saved = &in_git(row);
        let key = key_of(row);
        let restored = self.change_checkout(ctx, lease, &key, |ctx, client| async move {
            client
                .restore_saved_checkout(&ctx, &row.main_repo, saved)
                .await
        });
        if let Err(err) = restored.await {
            let failure = err.to_string();
            if err.refusal().is_some() {
                let _ = self.back_to_saved(row, &failure).await;
                return Err(err.within(&format!("{path} stays saved")));
            }
            let now = self.clock.wall();
            let noted = self
                .store
                .note_saved_checkout_failure(generation, &failure, now);
            let _ = noted.await;
            let held = &row.git_ref;
            return Err(err.within(&format!(
                "putting {path} back did not verify; it stays there for inspection and its saved work stays at {held}"
            )));
        }
        crashpoint::at(SAVED_CHECKOUT_RESTORED).await;
        pausepoint::at(SAVED_CHECKOUT_RESTORED).await;
        if let Err(err) = self.set_up_restored_checkout(ctx, row).await {
            self.take_back_restore(ctx, row, &err, lease).await?;
            return Err(err.within(&format!(
                "{path} stays saved, because setting it up again failed"
            )));
        }
        self.finish_restore(ctx, row, lease).await;
        Ok(())
    }

    async fn matches_saved(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
        with_ignored: bool,
    ) -> Result<()> {
        let (git, saved) = (&self.repositories.git, &in_git(row));
        git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move {
                client
                    .matches_saved_checkout(&ctx, &row.main_repo, saved, with_ignored)
                    .await
            },
        )
        .await
    }

    async fn set_up_restored_checkout(&self, ctx: &CancelCtx, row: &SavedCheckout) -> Result<()> {
        if row.setup.is_empty() {
            return Ok(());
        }
        self.restore_worktree_setup(ctx, row).await?;
        self.matches_saved(ctx, row, true).await
    }

    async fn take_back_restore(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
        cause: &Error,
        lease: &CheckoutLease,
    ) -> Result<()> {
        let (path, failure) = (&row.path, cause.to_string());
        let ctx = &ctx.without_cancel();
        let key = key_of(row);
        let undone = self.change_checkout(ctx, lease, &key, |ctx, client| async move {
            client.take_back_restore(&ctx, &row.main_repo, path).await
        });
        if let Err(err) = undone.await {
            let now = self.clock.wall();
            let noted = self
                .store
                .note_saved_checkout_failure(&row.generation, &failure, now);
            let _ = noted.await;
            let held = &row.git_ref;
            return Err(err.within(&format!(
                "setting {path} up again failed ({failure}), and taking it back out failed too; its saved work stays at {held}"
            )));
        }
        let recorded = self.back_to_saved(row, &failure).await;
        recorded.map(drop).map_err(stored(format!(
            "{path} was taken back out after {failure}, but recording it as saved failed"
        )))
    }

    async fn finish_restore(&self, ctx: &CancelCtx, row: &SavedCheckout, lease: &CheckoutLease) {
        let (path, saved) = (&row.path, &in_git(row));
        let ctx = &ctx.without_cancel();
        let key = key_of(row);
        let released = self.change_checkout(ctx, lease, &key, |ctx, client| async move {
            client
                .release_saved_checkout(&ctx, &row.main_repo, saved)
                .await
        });
        if let Err(err) = released.await {
            let held = &row.git_ref;
            self.logf(&format!(
                "worktree {path}: put back, but releasing {held} failed: {err}"
            ));
        }
        crashpoint::at(SAVED_CHECKOUT_RELEASED).await;
        if let Err(err) = self.store.forget_saved_checkout(&row.generation).await {
            let generation = &row.generation;
            self.logf(&format!(
                "worktree {path}: put back, but forgetting generation {generation} failed: {err}"
            ));
        }
        self.register_created_worktree(&row.main_repo, path, &row.branch, row.plugins.clone())
            .await;
    }

    /// Takes the saves and restores that the last daemon left halfway, before anything else can use their checkouts.
    pub async fn claim_leftover_saves(&self) -> Vec<SavedCheckout> {
        match self.store.unsettled_saved_checkouts().await {
            Ok(rows) => {
                self.repositories
                    .checkouts
                    .claim_leftovers(rows.iter().map(|row| row.generation.clone()));
                rows
            }
            Err(err) => {
                self.logf(&format!(
                    "saved checkouts: reading the unsettled ones failed: {err}"
                ));
                Vec::new()
            }
        }
    }

    pub async fn settle_leftover_saves(self: &Arc<Self>, rows: Vec<SavedCheckout>) {
        for row in rows {
            let checkouts = &self.repositories.checkouts;
            let settled = async {
                let maintenance = &self.repositories.maintenance;
                let ctx = CancelCtx::background();
                let protection = maintenance.protect_from_automatic_cleanup(&ctx).await;
                let key = CheckoutKey::of(&row.path, &row.main_repo, &row.branch);
                let restore = row.phase == SAVED_CHECKOUT_RESTORING;
                let lease = checkouts.acquire_settling(protection.ctx(), key, restore);
                let lease = lease.await?;
                self.settle_saved_checkout(protection.ctx(), &row, lease)
                    .await
            };
            let settled = settled.await;
            checkouts.leftover_settled(&row.generation);
            if let Err(err) = settled {
                self.logf(&format!(
                    "saved checkout {} at {} ({}): {err}",
                    row.generation, row.path, row.phase
                ));
            }
        }
        pausepoint::at(SAVED_CHECKOUTS_SETTLED).await;
    }

    pub async fn is_worktree_of_repo(
        &self,
        ctx: &CancelCtx,
        main_repo: &str,
        path: &str,
    ) -> Result<bool> {
        let (path, repo) = (&canonical(path).await, &canonical(main_repo).await);
        let git = &self.repositories.git;
        git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move {
                let entries = client.observe_live_worktrees(&ctx, repo).await?;
                if path == repo || !entries.iter().any(|entry| entry.path == *path) {
                    return Ok(false);
                }
                let root = client.repo_root(&ctx, path).await;
                Ok(root.is_ok_and(|root| root == *path))
            },
        )
        .await
    }

    async fn left_for_recovery(&self, row: &SavedCheckout, err: Error) -> Result<()> {
        let (failure, now) = (err.to_string(), self.clock.wall());
        let noted = self
            .store
            .note_saved_checkout_failure(&row.generation, &failure, now);
        let _ = noted.await;
        Err(err.within("left for an explicit recovery"))
    }

    async fn settle_saved_checkout(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &SavedCheckout,
        lease: CheckoutLease,
    ) -> Result<()> {
        let (path, repo, reference) = (&row.path, &row.main_repo, &row.git_ref);
        let _settled = SettledBeforeRelease(self, &row.generation);
        let missing = missing(path).await;
        if row.phase == SAVED_CHECKOUT_SAVING {
            if row.commit.is_empty() {
                return self.forget_unrecorded_save(ctx, row, &lease).await;
            }
            if !missing {
                self.release_unused_generation(ctx, row, &in_git(row), &lease)
                    .await;
                return Ok(());
            }
            let known = self.store.worktree(path).await;
            let wt = known.unwrap_or_else(|| Worktree {
                path: path.clone(),
                main_repo: repo.clone(),
                branch: row.branch.clone(),
                ..Worktree::default()
            });
            let finished = self.finish_interrupted_removal(ctx, &wt, row, lease).await;
            finished.map_err(RemovalFailure::into_error)?;
            self.record_worktree_removal(&wt, &interrupted_removal(), self.clock.wall())
                .await;
            return Ok(());
        }
        if missing {
            let recorded = self.back_to_saved(row, "").await;
            return recorded
                .map(drop)
                .map_err(|err| Error::new(err.to_string()));
        }
        let git = &self.repositories.git;
        let held = git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move { client.saved_ref_commit(&ctx, repo, reference).await },
        );
        if held.await?.is_empty() {
            if self.is_worktree_of_repo(ctx, repo, path).await? {
                self.finish_restore(ctx, row, &lease).await;
                return Ok(());
            }
            let why = format!(
                "saved ref {reference} is gone and {path} is not a valid worktree of {repo}"
            );
            return self.left_for_recovery(row, Error::new(why)).await;
        }
        if row.setup.is_empty() {
            if let Err(err) = self.matches_saved(ctx, row, false).await {
                return self.left_for_recovery(row, err).await;
            }
            self.finish_restore(ctx, row, &lease).await;
            return Ok(());
        }
        if !row.failure.is_empty() {
            let failure = &row.failure;
            return Err(Error::new(format!(
                "left for an explicit recovery: {failure}"
            )));
        }
        if let Err(err) = self.matches_saved(ctx, row, true).await {
            return self.left_for_recovery(row, err).await;
        }
        let stopped = Error::new("attn stopped before its plugins finished setting it up again");
        self.take_back_restore(ctx, row, &stopped, &lease).await
    }
}

/// Dropped before the lease, so that whoever waits for the checkout finds it settled.
struct SettledBeforeRelease<'a>(&'a Daemon, &'a str);

impl Drop for SettledBeforeRelease<'_> {
    fn drop(&mut self) {
        self.0.repositories.checkouts.leftover_settled(self.1);
    }
}

fn unsaved(path: &str) -> String {
    format!("removing {path} did not finish; delete it again to finish saving it")
}

pub const REOPEN: GitTask = GitTask::interactive(GitTaskKind::Reopen);
