use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_foundation::who::Actor;
use attn_git::checkout::{LocalPath, Verdict};
use attn_git::checkout_coordinator::{
    CheckoutKey, CheckoutLease, LeaseKind, canonical, checkout_mutation, path_at_or_below,
};
use attn_git::failure::DeleteFailure;
use attn_git::git::{ChangedWork, Client, WorktreeEntry, generate_worktree_path};
use attn_git::git_executor::{GitLane, GitTask, GitTaskKind};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_git::{Error, Result, disk};
use attn_machine::jobs::{CRON_KEY, EnqueueOptions};
use attn_protocol::{
    Command, CreateWorktreeFromBranchMessage, CreateWorktreeMessage, CreateWorktreeResultMessage,
    DeleteWorktreeMessage, DeleteWorktreeResultMessage, GitOperationKind, ProfileRef, Response,
    Worktree as WireWorktree, WorktreeCreation, WorktreeRemovalPlan, WorktreeRemovalPrepareMessage,
    WorktreeRemovedMessage,
};
use attn_rt::bus::Event;
use attn_rt::golang::{filepath, rfc3339, rfc3339_local, zero_time};
use attn_rt::receive::{
    Beside, From, Recovery, Refusal, Rules, Scope, SocketCaller, within_profile_shared,
};
use attn_rt::{CancelCtx, files};
use attn_store::{SAVED_CHECKOUT_SAVING, SetupPlugins, Worktree};
use serde::Serialize;
use serde_json::{Value, json};

use crate::native_build_cache::PRUNE_KIND;
use crate::outcome;
use crate::prelude::*;
use crate::worktree_recovery::unsaved_preview;
use crate::worktree_registry::{WORKTREE_CREATED, WORKTREE_DELETED};
use crate::worktree_removed::actor_of;
use attnd_api::repositories::worktree_recovery::of_client_profile;
use attnd_base::daemon::command_scope::{profile_asked, profile_named_by_home};
use attnd_base::daemon::facts::WORKTREE_SESSIONS_REMOVED;
use attnd_base::plugins::worktree::BeforeCreate;
use attnd_base::repositories::error_of;
use attnd_base::repositories::worktree::{DeleteOptions, WorktreeRequest};
use attnd_base::repositories::worktree_recovery::WorktreeAccess;
use attnd_base::repositories::worktree_saved::{Removal, RemovalFailure, SavedReturn, kept};
use attnd_base::repositories::worktree_surface::normalized;
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_base::sessions::projections::SESSIONS_UPDATED;
use attnd_base::terminals::bindings::TERMINAL_BINDINGS_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const CRASH_DROPPED_FOLDER_GONE: &str = "dropped-launch-folder-gone";

#[derive(Debug, Clone)]
pub struct DeleteError {
    pub err: Error,
    pub kind: DeleteFailure,
    /// The unfinished changes that the user can approve to be saved.
    pub unsaved: Option<Box<ChangedWork>>,
}

impl DeleteError {
    fn new(kind: DeleteFailure, err: Error) -> DeleteError {
        DeleteError {
            err,
            kind,
            unsaved: None,
        }
    }
}

impl std::convert::From<RemovalFailure> for DeleteError {
    fn from(failure: RemovalFailure) -> DeleteError {
        let (kind, unsaved) = match &failure {
            RemovalFailure::Kept(kept) => (kept.kind, kept.unsaved.clone()),
            RemovalFailure::Provider(_) => (DeleteFailure::ProviderError, None),
            RemovalFailure::Failed(_) => (DeleteFailure::GitError, None),
        };
        DeleteError {
            err: failure.into_error(),
            kind,
            unsaved,
        }
    }
}

#[methods]
impl DeleteOptions {
    pub fn action_and_reason(&self) -> (&str, &str) {
        match self.action.as_str() {
            "" => ("deleted", "at your request"),
            action => (action, &self.reason),
        }
    }

    pub fn note(&self, wt: &Worktree) -> String {
        let (action, reason) = self.action_and_reason();
        let (path, branch, repo) = (&wt.path, &wt.branch, &wt.main_repo);
        format!("attn {action} the worktree {path} (branch {branch} of {repo}): {reason}.")
    }
}

fn created_at(wt: &Worktree) -> String {
    match wt.created_at {
        Some(at) => rfc3339_local(at),
        None => rfc3339(zero_time()),
    }
}

pub fn stored_worktrees(stored: &[Worktree]) -> Vec<WireWorktree> {
    let shown = stored.iter().map(|wt| WireWorktree {
        path: wt.path.clone(),
        branch: wt.branch.clone(),
        main_repo: wt.main_repo.clone(),
        created_at: Some(created_at(wt)),
        ..WireWorktree::default()
    });
    shown.collect()
}

/// What git lists, with the dates that attn knows.
pub fn listed_worktrees(
    main_repo: &str,
    live: Vec<WorktreeEntry>,
    stored: &[Worktree],
) -> Vec<WireWorktree> {
    let others = live.into_iter().filter(|entry| entry.path != main_repo);
    let shown = others.map(|entry| WireWorktree {
        created_at: stored
            .iter()
            .find(|wt| wt.path == entry.path)
            .map(created_at),
        path: entry.path,
        branch: entry.branch,
        main_repo: main_repo.into(),
        ..WireWorktree::default()
    });
    shown.collect()
}

/// Why a worktree in which sessions work is not removed.
pub fn worktree_in_use(profile: &str, own: &[String], others: bool) -> (DeleteFailure, String) {
    let named = own.join(", ");
    if !others {
        let why = format!(
            "sessions work in it ({named}); close them first, or delete it with its sessions closed"
        );
        return (DeleteFailure::InUse, why);
    }
    let why = if profile.is_empty() {
        "sessions work in it; name their profile with --profile to close them".into()
    } else if own.is_empty() {
        "a session of another profile works in it".into()
    } else {
        format!("sessions work in it ({named}), and so does a session of another profile")
    };
    (DeleteFailure::Kept, why)
}

fn text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

async fn gone(path: &str) -> bool {
    let path = path.to_string();
    let looked = files::outside(move |fs| disk::stat(fs, path)).await;
    looked.is_err_and(|err| err.not_found())
}

#[methods]
impl WorktreeRequest {
    pub fn local_branch(&self) -> &str {
        match self.existing {
            true => self.branch.strip_prefix("origin/").unwrap_or(&self.branch),
            false => &self.branch,
        }
    }

    pub fn from(&self) -> &str {
        match self.existing {
            true => &self.branch,
            false => &self.starting_from,
        }
    }

    pub async fn path(&self) -> String {
        match self.requested_path.as_str() {
            "" => {
                canonical(&generate_worktree_path(
                    &self.main_repo,
                    self.local_branch(),
                ))
                .await
            }
            path => canonical(path).await,
        }
    }

    pub fn before_create(&self) -> BeforeCreate {
        BeforeCreate {
            main_repo: self.main_repo.clone(),
            branch: self.local_branch().into(),
            starting_from: self.from().into(),
            requested_path: not_empty(&self.requested_path),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct MadeWorktree {
    pub path: String,
    pub branch: String,
    /// attn had saved it and put it back.
    pub put_back: bool,
}

impl MadeWorktree {
    fn put_back(path: &str, branch: &str) -> MadeWorktree {
        MadeWorktree {
            path: path.into(),
            branch: branch.into(),
            put_back: true,
        }
    }
}

fn not_empty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.into())
}

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.app(
        Daemon::answer_create_worktree,
        Beside,
        of_worktree_access(|m: &CreateWorktreeMessage| (text(&m.host), text(&m.path))),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.refuse_worktree_creation(client, &m.request_id, refusal)
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_create_worktree_from_branch,
        Beside,
        of_worktree_access(|m: &CreateWorktreeFromBranchMessage| (text(&m.host), text(&m.path))),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.refuse_worktree_creation(client, &m.request_id, refusal)
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_delete_worktree,
        Beside,
        of_client_profile(|m: &DeleteWorktreeMessage| &m.profile),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_delete_worktree),
            ..Rules::default()
        },
    );
    c.socket(
        Daemon::serve_create_worktree,
        of_worktree_access(|m: &CreateWorktreeMessage| (text(&m.host), text(&m.path))),
        Recovery::Served,
    );
    c.socket(
        Daemon::serve_delete_worktree,
        of_client_profile(|m: &DeleteWorktreeMessage| &m.profile),
        Recovery::Served,
    );
    c.machine(
        false,
        |d: Arc<Daemon>, _, m: DeleteWorktreeMessage| async move {
            Ok(d.delete_worktree_here(m).await)
        },
    );
    c.machine(
        false,
        |d: Arc<Daemon>, ctx, m: WorktreeRemovalPrepareMessage| async move {
            let target = d.origin_host(&ctx);
            let plan = d.prepare_worktree_removal_here(&target, &m.main_repo, &m.path, &m.branch);
            Ok(plan.await?)
        },
    );
    c.machine(
        false,
        |d: Arc<Daemon>, ctx, m: WorktreeRemovedMessage| async move {
            let target = d.origin_host(&ctx);
            let (seeds, note) = (m.seeds.unwrap_or_default(), m.note.unwrap_or_default());
            let by = actor_of(m.by.as_ref().map_or("", attn_protocol::ActorRef::as_str));
            d.worktree_removed_here(&target, &m.path, &seeds, &note, by)
                .await;
            Ok(json!({}))
        },
    );
    f.projections
        .on([WORKTREE_SESSIONS_REMOVED], |d, _| async move {
            d.project_snapshot(SESSIONS_UPDATED).await;
            d.project_snapshot(TERMINAL_BINDINGS_UPDATED).await;
        });
}

/// For a command that may name the folder of a worktree on this machine: one that the caller's profile may touch.
fn of_worktree_access<M: Sync + 'static>(folder: fn(&M) -> (&str, &str)) -> Scope<Daemon, M> {
    within_profile_shared(move |d: &Arc<Daemon>, profile, m: &M| {
        let (host, path) = folder(m);
        let path = if d.is_here(host) { path.trim() } else { "" };
        Box::pin(d.require_worktree_access_in_profile(profile, path))
    })
}

#[methods]
impl Daemon {
    /// Makes the worktree on the machine that the message names. One that failed halfway may have a folder too.
    async fn make_worktree<M: Command + Serialize + Send + 'static>(
        self: &Arc<Self>,
        asked: M,
    ) -> WorktreeCreation {
        let made = self.call(&CancelCtx::background(), asked).await;
        made.unwrap_or_else(|err| WorktreeCreation {
            error: Some(err.to_string()),
            ..WorktreeCreation::default()
        })
    }

    fn answer_worktree_creation(
        &self,
        client: &Arc<WsClient>,
        request_id: Option<String>,
        made: WorktreeCreation,
    ) {
        let result = CreateWorktreeResultMessage {
            request_id,
            success: made.error.is_none(),
            path: Some(made.path),
            error: made.error,
            ..CreateWorktreeResultMessage::new()
        };
        self.send_to_client(client, &result);
    }

    fn refuse_worktree_creation(
        &self,
        client: &Arc<WsClient>,
        request_id: &Option<String>,
        refusal: &Refusal,
    ) {
        let result = CreateWorktreeResultMessage {
            request_id: request_id.clone(),
            error: Some(refusal.reason().into()),
            ..CreateWorktreeResultMessage::new()
        };
        self.send_to_client(client, &result);
    }

    async fn answer_create_worktree(self: Arc<Self>, from: From<Self>, m: CreateWorktreeMessage) {
        let (request_id, branch) = (m.request_id.clone(), m.branch.clone());
        let (host, main_repo) = (text(&m.host).to_string(), m.main_repo.clone());
        let made = self.make_worktree(m).await;
        let path = &made.path;
        match &made.error {
            None => {
                self.record_local_worktree_creator(&host, &main_repo, path, &from.profile)
                    .await;
                self.logf(&format!("Create worktree succeeded: {branch} at {path}"));
            }
            Some(err) => self.logf(&format!("Create worktree failed for {branch}: {err}")),
        }
        self.answer_worktree_creation(&from.client, request_id, made);
    }

    async fn answer_create_worktree_from_branch(
        self: Arc<Self>,
        from: From<Self>,
        m: CreateWorktreeFromBranchMessage,
    ) {
        let (request_id, branch) = (m.request_id.clone(), m.branch.clone());
        let (host, main_repo) = (text(&m.host).to_string(), m.main_repo.clone());
        let made = self.make_worktree(m).await;
        let path = &made.path;
        match &made.error {
            None => {
                self.record_local_worktree_creator(&host, &main_repo, path, &from.profile)
                    .await;
                self.logf(&format!(
                    "Create worktree from branch succeeded: {branch} at {path}"
                ));
            }
            Some(err) => self.logf(&format!(
                "Create worktree from branch failed for {branch}: {err}"
            )),
        }
        self.answer_worktree_creation(&from.client, request_id, made);
    }

    async fn serve_create_worktree(
        self: Arc<Self>,
        from: SocketCaller,
        m: CreateWorktreeMessage,
    ) -> Value {
        let (host, main_repo) = (text(&m.host).to_string(), m.main_repo.clone());
        let made = self.make_worktree(m).await;
        if let Some(err) = made.error {
            return outcome(Err(err));
        }
        self.record_local_worktree_creator(&host, &main_repo, &made.path, &from.profile)
            .await;
        outcome(Ok(()))
    }

    async fn answer_delete_worktree(self: Arc<Self>, from: From<Self>, m: DeleteWorktreeMessage) {
        let path = m.path.clone();
        let access = WorktreeAccess::of(self.life.ctx(), &from.profile);
        let result = self.delete_worktree(m, &access, Actor::USER).await;
        match result.success {
            true => self.logf(&format!("Delete worktree succeeded: {path}")),
            false => self.logf(&format!(
                "Delete worktree failed for {path}: {}",
                text(&result.error)
            )),
        }
        self.send_to_client(&from.client, &result);
        #[expect(
            clippy::disallowed_methods,
            reason = "it is told after the answer, also when the deletion failed"
        )]
        self.publish_fact(WORKTREE_SESSIONS_REMOVED, &path).await;
    }

    fn refuse_delete_worktree(
        &self,
        client: &Arc<WsClient>,
        m: &DeleteWorktreeMessage,
        refusal: &Refusal,
    ) {
        let result = DeleteWorktreeResultMessage {
            request_id: m.request_id.clone(),
            path: m.path.clone(),
            reason_kind: Some(DeleteFailure::Kept.as_str().into()),
            error: Some(refusal.reason().into()),
            ..DeleteWorktreeResultMessage::new()
        };
        self.send_to_client(client, &result);
    }

    async fn serve_delete_worktree(
        self: Arc<Self>,
        from: SocketCaller,
        m: DeleteWorktreeMessage,
    ) -> Response {
        let named = profile_asked(&m.profile);
        let profile = self.socket_worktree_profile(&from, named).await;
        let profile = match profile {
            Err(err) if m.save_changes.is_some() || !named.is_empty() => {
                return Response {
                    error: Some(err.to_string()),
                    ..Response::default()
                };
            }
            profile => profile.unwrap_or_default(),
        };
        let access = WorktreeAccess::of(self.life.ctx(), &profile);
        let by = self.session_or_owner(&from.session).await;
        let by = by.unwrap_or(Actor::USER);
        let result = self.delete_worktree(m, &access, by).await;
        Response {
            ok: result.success,
            error: result.error.clone(),
            delete_worktree_result: Some(result),
            ..Response::default()
        }
    }

    pub async fn resolve_worktree_repository(&self, ctx: &CancelCtx, repo: &str) -> Result<String> {
        let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
        let main_repo = self.resolve_main_repo(ctx, task, repo).await?;
        self.store.monitor_worktree_repository(&main_repo).await;
        Ok(main_repo)
    }

    /// Puts back the worktree that attn saved there, or makes a new one.
    pub async fn make_worktree_claimed(
        &self,
        protection: &ForegroundProtection,
        asked: &WorktreeRequest,
        lease: &mut CheckoutLease,
    ) -> Result<MadeWorktree> {
        if let Some(back) = self
            .put_back_saved_worktree_claimed(protection, asked, lease)
            .await?
        {
            return Ok(back);
        }
        let ctx = protection.ctx();
        let (repo, branch) = (&asked.main_repo, asked.local_branch());
        let provided = self
            .dispatch_worktree_create_provider(ctx, &asked.before_create(), asked.recovering)
            .await?;
        let (made, provider) = match provided {
            Some(provided) => {
                let path = canonical(&provided.path).await;
                let key = CheckoutKey::of(&path, repo, &provided.branch);
                lease.expand(ctx, key).await?;
                let made = MadeWorktree {
                    path,
                    branch: provided.branch,
                    put_back: false,
                };
                (made, provided.plugin)
            }
            None => {
                let path = asked.path().await;
                let key = CheckoutKey::of(&path, repo, branch);
                let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
                let (git, at) = (&self.repositories.git, &path[..]);
                let made = checkout_mutation(
                    git,
                    ctx,
                    Some(lease),
                    &key,
                    task,
                    |ctx, client| async move {
                        if asked.existing {
                            return self.check_out_worktree(&ctx, &client, asked, at).await;
                        }
                        let from = &asked.starting_from;
                        self.fetch_starting_point(&ctx, &client, repo, from).await;
                        client
                            .create_worktree_from_point(
                                &ctx,
                                repo,
                                &asked.branch,
                                at,
                                from,
                                &asked.lock,
                            )
                            .await
                    },
                );
                made.await?;
                let made = MadeWorktree {
                    path,
                    branch: branch.into(),
                    put_back: false,
                };
                (made, String::new())
            }
        };
        let setup = self.setup_of_new_worktree(&provider);
        self.register_created_worktree(repo, &made.path, &made.branch, Some(setup))
            .await;
        Ok(made)
    }

    async fn put_back_saved_worktree_claimed(
        &self,
        protection: &ForegroundProtection,
        asked: &WorktreeRequest,
        lease: &CheckoutLease,
    ) -> Result<Option<MadeWorktree>> {
        let ctx = protection.ctx();
        let (repo, branch) = (&asked.main_repo, asked.local_branch());
        let target = &asked.path().await;
        let rows = self
            .store
            .across_profiles(
                "worktree creation checks saved checkouts across profiles for path/branch conflicts",
            )
            .saved_checkouts_for(repo, target, branch)
            .await;
        if rows.map_err(|err| Error::new(err.to_string()))?.is_empty() {
            return Ok(None);
        }
        let row = match self.saved_return_for_claimed(repo, target, branch).await? {
            SavedReturn::Refused(why) | SavedReturn::Pending(why) => {
                return Err(Error::new(format!("attn holds saved work there: {why}")));
            }
            SavedReturn::Nothing => {
                self.require_finished_checkout_claimed(target).await?;
                if asked.existing && Verdict::local(&LocalPath::here(target)).await.present() {
                    let there = self.read_worktree_from_git(ctx, target).await;
                    if there.is_some_and(|wt| wt.branch.trim() == branch) {
                        return Ok(Some(MadeWorktree::put_back(target, branch)));
                    }
                }
                return Ok(None);
            }
            SavedReturn::Saved(row) => row,
        };
        let (path, saved) = (&row.path, &row.branch);
        if !asked.existing {
            return Err(Error::new(format!(
                "attn holds saved work of {path} on branch {saved}; a new branch cannot start over it"
            )));
        }
        if let Some(moved) = self.check_saved_tip(ctx, &row).await? {
            return Err(Error::new(moved));
        }
        if !Verdict::local(&LocalPath::here(path)).await.missing() {
            return Err(Error::new(format!(
                "{path} is taken, so the saved worktree stays saved"
            )));
        }
        lease.set_kind(LeaseKind::Restoring);
        self.restore_saved_checkout(protection, &row, lease).await?;
        Ok(Some(MadeWorktree::put_back(path, saved)))
    }

    /// Fetches the branch of a remote that a new worktree starts from. Without it, the worktree starts from what is here.
    async fn fetch_starting_point(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        main_repo: &str,
        from: &str,
    ) {
        let Some((remote, branch)) = from.split_once('/') else {
            return;
        };
        let remotes = client.list_remotes(ctx, main_repo).await;
        if !remotes.is_ok_and(|remotes| remotes.iter().any(|known| known == remote)) {
            return;
        }
        let fetched = client.fetch_remote_branch(ctx, main_repo, remote, branch);
        if let Err(err) = fetched.await {
            self.logf(&format!(
                "Warning: could not fetch {from} before creating worktree: {err}"
            ));
        }
    }

    async fn check_out_worktree(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        asked: &WorktreeRequest,
        path: &str,
    ) -> Result<()> {
        let (repo, branch) = (&asked.main_repo, &asked.branch);
        client.prune_worktrees(ctx, repo).await?;
        if !branch.starts_with("origin/") {
            return client
                .create_worktree_from_branch(ctx, repo, branch, path, &asked.lock)
                .await;
        }
        if asked.fetch {
            self.fetch_starting_point(ctx, client, repo, branch).await;
        }
        let made = client.create_worktree_from_remote_branch(ctx, repo, branch, path, &asked.lock);
        made.await.map(drop)
    }

    pub async fn register_created_worktree(
        &self,
        main_repo: &str,
        path: &str,
        branch: &str,
        setup: SetupPlugins,
    ) {
        let wt = Worktree {
            path: path.into(),
            branch: branch.into(),
            main_repo: main_repo.into(),
            created_at: Some(self.clock.wall()),
            setup,
            ..Worktree::default()
        };
        let shown = stored_worktrees(std::slice::from_ref(&wt)).remove(0);
        let created = Event::with_payload(WORKTREE_CREATED, path, &shown);
        if self.store.add_worktree(wt, vec![created]).await {
            self.announce_committed().await;
        }
    }

    pub(super) async fn read_worktree_from_git(
        &self,
        ctx: &CancelCtx,
        path: &str,
    ) -> Option<Worktree> {
        let git = &self.repositories.git;
        let read = git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move {
                let root = client.repo_root(&ctx, path).await?;
                let main_repo = client.resolve_main_repo_path(&ctx, &root).await;
                let entries = client.observe_live_worktrees(&ctx, &main_repo).await?;
                Ok((main_repo, entries))
            },
        );
        let (main_repo, entries) = read.await.ok()?;
        let entry = entries.into_iter().find(|entry| entry.path == path)?;
        if main_repo.is_empty() {
            return None;
        }
        let branch = &entry.branch;
        self.logf(&format!(
            "Found worktree in Git: {path} (branch: {branch}, main: {main_repo})"
        ));
        Some(Worktree {
            path: entry.path,
            branch: entry.branch,
            main_repo,
            ..Worktree::default()
        })
    }

    async fn worktree_of_interrupted_removal(&self, path: &str) -> Result<Option<Worktree>> {
        let rows = self.saved_checkouts_at("", path).await;
        let rows = rows.map_err(|err| Error::new(err.to_string()))?;
        let mut rows = rows.into_iter();
        let row = rows.find(|row| row.phase == SAVED_CHECKOUT_SAVING && !row.commit.is_empty());
        Ok(row.map(|row| Worktree {
            path: row.path,
            branch: row.branch,
            main_repo: row.main_repo,
            ..Worktree::default()
        }))
    }

    /// Removes a worktree for a person or an agent. Its unfinished work is saved only as they approved.
    pub async fn do_delete_worktree(
        self: &Arc<Self>,
        path: &str,
        opts: &DeleteOptions,
    ) -> std::result::Result<(), DeleteError> {
        let maintenance = &self.repositories.maintenance;
        let ctx = CancelCtx::background();
        let protection = maintenance.protect_from_automatic_cleanup(&ctx).await;
        self.delete_protected(&protection, path, opts).await
    }

    pub async fn delete_protected(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        path: &str,
        opts: &DeleteOptions,
    ) -> std::result::Result<(), DeleteError> {
        let path = &canonical(path).await;
        let owners = self.worktree_owner_profiles(path, &opts.requester).await;
        let operation = self
            .begin_git_operation(GitOperationKind::DeleteWorktree, path, owners)
            .await;
        let deleted = self.delete_claimed(protection, path, opts).await;
        operation.finish_delete(self, deleted.as_ref().err()).await;
        deleted
    }

    async fn delete_claimed(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        path: &str,
        opts: &DeleteOptions,
    ) -> std::result::Result<(), DeleteError> {
        let git_error = |err| DeleteError::new(DeleteFailure::GitError, err);
        let ctx = protection.ctx();
        let key = self.checkout_key_for_path(path).await;
        let checkouts = &self.repositories.checkouts;
        let lease = checkouts.acquire_exclusive(ctx, key, LeaseKind::Removing);
        let mut lease = lease.await.map_err(git_error)?;
        let found = loop {
            let mut found = self.store.worktree(path).await;
            if found.is_none() {
                found = self.read_worktree_from_git(ctx, path).await;
            }
            if found.is_none() {
                let interrupted = self.worktree_of_interrupted_removal(path).await;
                found = interrupted.map_err(git_error)?;
            }
            let Some(wt) = &found else {
                break None;
            };
            let covered = CheckoutKey::of(path, &wt.main_repo, &wt.branch);
            if !lease.expand(ctx, covered).await.map_err(git_error)? {
                break found;
            }
        };
        if let Some((kind, why)) = self.kept_by_sessions(path, opts).await {
            let err = Error::new(format!("kept {path}: {why}"));
            return Err(DeleteError::new(kind, err));
        }
        let Some(mut wt) = found else {
            if !gone(path).await {
                let err = Error::new(format!("worktree not found in registry: {path}"));
                return Err(DeleteError::new(DeleteFailure::NotFound, err));
            }
            self.logf(&format!(
                "Worktree {path} doesn't exist and not in registry, treating as already deleted"
            ));
            #[expect(
                clippy::disallowed_methods,
                reason = "the worktree was not in the store"
            )]
            self.publish_fact(WORKTREE_DELETED, path).await;
            drop(lease);
            let told = self
                .tell_worktree_removed(ctx, path, None, None, &opts.by)
                .await;
            return told.map_err(|err| {
                git_error(err.within(&format!(
                    "worktree {path} is gone, but closing its sessions failed"
                )))
            });
        };
        let following = self
            .save_and_remove_checkout(protection, &mut wt, opts, lease)
            .await?;
        self.record_worktree_removal(&wt, opts, self.clock.wall())
            .await;
        following.done().await.map_err(git_error)
    }

    /// Throws away the worktree of a launch that never started. Its branch goes too when the launch made it.
    pub async fn dispose_unstarted_launch(
        self: &Arc<Self>,
        protection: &dyn CleanupProtection,
        wt: &Worktree,
        branch_made: bool,
        opts: &DeleteOptions,
        lease: CheckoutLease,
    ) -> Removal<()> {
        let ctx = protection.ctx();
        let (path, repo, branch) = (&wt.path, &wt.main_repo, &wt.branch);
        let rows = self.saved_checkouts_at(repo, path).await.map_err(|err| {
            Error::new(format!(
                "kept {path}: reading its saved generations failed: {err}"
            ))
        })?;
        if !rows.is_empty() {
            let why = "it holds work attn saved before, so it is not the launch's to throw away";
            return Err(kept(path, why));
        }
        let plan = self.plan_worktree_removal(ctx, wt);
        let plan = plan
            .await
            .map_err(|err| err.within(&format!("worktree {path} was left in place")))?;
        let delete_branch =
            branch_made && self.worktree_branch_is_deletable(branch, plan.keep_branch);
        let provided = match gone(path).await {
            true => Ok(false),
            false => {
                self.dispatch_worktree_delete_provider(repo, path, branch)
                    .await
            }
        };
        let handled = !matches!(provided, Ok(false));
        if handled && !self.worktree_deletion_happened(ctx, repo, path).await {
            let err = provided.err().unwrap_or_else(|| {
                Error::new(
                    "worktree delete provider reported success but the worktree still exists",
                )
            });
            return Err(RemovalFailure::Provider(err));
        }
        let key = CheckoutKey::of(path, repo, branch);
        let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
        let git = &self.repositories.git;
        let removed = checkout_mutation(
            git,
            ctx,
            Some(&lease),
            &key,
            task,
            |ctx, client| async move {
                if handled {
                    let forgotten = client.forget_missing_worktree(&ctx, repo, path).await;
                    forgotten.map_err(|err| {
                        err.within(&format!(
                            "provider removed {path} but clearing its registration failed"
                        ))
                    })?;
                } else {
                    client.delete_worktree(&ctx, repo, path, true).await?;
                }
                crashpoint::at(CRASH_DROPPED_FOLDER_GONE).await;
                if delete_branch {
                    self.delete_worktree_branch(&ctx, &client, repo, branch)
                        .await;
                }
                Ok(())
            },
        );
        removed.await?;
        let _ = self
            .finalize_deleted_worktree(wt, None, Some(plan.seeds), opts, lease)
            .await?;
        Ok(())
    }

    /// Asks the home which seeds were worked on in the worktree, before it goes.
    pub async fn plan_worktree_removal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        wt: &Worktree,
    ) -> Result<WorktreeRemovalPlan> {
        let asked = WorktreeRemovalPrepareMessage {
            main_repo: wt.main_repo.clone(),
            path: wt.path.clone(),
            branch: wt.branch.clone(),
            ..WorktreeRemovalPrepareMessage::new()
        };
        self.call(ctx, asked).await.map_err(error_of)
    }

    /// The home's part before a worktree of the machine `target` goes: which seeds were worked on in it.
    pub async fn prepare_worktree_removal_here(
        self: &Arc<Self>,
        target: &str,
        main_repo: &str,
        path: &str,
        branch: &str,
    ) -> Result<WorktreeRemovalPlan> {
        self.capture_garden_executions_in_directory(target, path)
            .await;
        Ok(WorktreeRemovalPlan {
            seeds: self
                .seeds_for_worktree(target, main_repo, path, branch)
                .await?,
            keep_branch: self.garden_keeps_branch(target, main_repo, branch).await,
        })
    }

    async fn worktree_deletion_happened(
        &self,
        ctx: &CancelCtx,
        main_repo: &str,
        path: &str,
    ) -> bool {
        if gone(path).await {
            return true;
        }
        let listed = self.list_worktree_states(ctx, GitLane::Interactive, main_repo);
        let listed = listed.await;
        listed.is_ok_and(|states| !states.iter().any(|state| state.path == path))
    }

    fn worktree_branch_is_deletable(&self, branch: &str, keep: bool) -> bool {
        if !branch.is_empty() && keep {
            self.logf(&format!(
                "Preserved branch {branch} because an open seed can continue from it"
            ));
        }
        !branch.is_empty() && !keep
    }

    async fn delete_worktree_branch(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        main_repo: &str,
        branch: &str,
    ) {
        match client.delete_branch(ctx, main_repo, branch, true).await {
            Ok(()) => self.logf(&format!("Deleted branch {branch} along with worktree")),
            Err(err) => self.logf(&format!(
                "Warning: worktree deleted but failed to delete branch {branch}: {err}"
            )),
        }
    }

    pub async fn queue_native_build_cache_prune(&self) {
        let Some(jobs) = self.jobs.runner() else {
            return;
        };
        let options = EnqueueOptions {
            unique_key: CRON_KEY.into(),
            run_now: true,
            ..EnqueueOptions::default()
        };
        if let Err(err) = jobs.enqueue(PRUNE_KIND, options).await {
            self.logf(&format!("native build cache: queue a prune: {err}"));
        }
    }

    pub async fn close_worktree_sessions(self: &Arc<Self>, target: &str, path: &str, by: Actor) {
        let here = self.is_here(target);
        let place = async |path: &str| match path.trim() {
            "" => String::new(),
            path if here => normalized(path).await,
            path => filepath::clean(path),
        };
        let wanted = place(path).await;
        for session in self
            .store
            .across_profiles("worktree deletion closes sessions in path across all profiles")
            .sessions("")
            .await
        {
            let host = match self.store.session_host(session.id.as_str()).await {
                None => continue,
                Some((_, true)) => String::new(),
                Some((host, false)) => host,
            };
            if !self.same_machine(&host, target) {
                continue;
            }
            let directory = match here {
                true => {
                    let trimmed = session.directory.trimmed();
                    if trimmed.is_empty() {
                        String::new()
                    } else {
                        let local =
                            LocalPath::saved_here(&trimmed, "same_machine matched this machine");
                        normalized(local.as_str()).await
                    }
                }
                false => {
                    let trimmed = session.directory.trimmed();
                    match trimmed.is_empty() {
                        true => String::new(),
                        false => filepath::clean(trimmed.as_unverified_str()),
                    }
                }
            };
            if !path_at_or_below(&directory, &wanted) {
                continue;
            }
            let closing = self.close_session_of_deleted_worktree(session.id.as_str(), by.clone());
            if let Err(err) = closing.await {
                let id = &session.id;
                self.logf(&format!("close deleted worktree session {id}: {err}"));
            }
        }
    }

    /// The names of the sessions of the profile that work in the folder, and whether those of others do.
    pub async fn sessions_working_in(
        &self,
        host: &str,
        path: &str,
        profile: &str,
    ) -> (Vec<String>, bool) {
        let here = self.is_here(host);
        let root = match here {
            true => normalized(path).await,
            false if path.trim().is_empty() => String::new(),
            false => filepath::clean(path.trim()),
        };
        let (mut own, mut others) = (Vec::new(), false);
        for session in self
            .store
            .across_profiles(
                "worktree occupancy check counts sessions in caller and other profiles",
            )
            .sessions("")
            .await
        {
            if !self.same_machine(text(&session.host), host) {
                continue;
            }
            let directory = match here {
                true => match self.local_directory(&session).await {
                    Some(dir) => normalized(dir.as_str()).await,
                    None => continue,
                },
                false if session.directory.trimmed().is_empty() => continue,
                false => filepath::clean(session.directory.trimmed().as_unverified_str()),
            };
            if !path_at_or_below(&directory, &root) {
                continue;
            }
            if session.profile_id.as_str() != profile {
                others = true;
            } else if session.label.is_empty() {
                own.push(session.id.into_inner());
            } else {
                own.push(session.label);
            }
        }
        (own, others)
    }

    /// Why sessions keep the worktree, unless they are to be closed with it.
    pub async fn worktree_in_use(
        &self,
        host: &str,
        path: &str,
        opts: &DeleteOptions,
    ) -> Option<(DeleteFailure, String)> {
        let (own, others) = self.sessions_working_in(host, path, &opts.requester).await;
        (others || (!own.is_empty() && !opts.close_sessions))
            .then(|| worktree_in_use(&opts.requester, &own, others))
    }

    pub async fn delete_worktree(
        self: &Arc<Self>,
        asked: DeleteWorktreeMessage,
        access: &WorktreeAccess,
        by: Actor,
    ) -> DeleteWorktreeResultMessage {
        let (host, path) = (text(&asked.host).to_string(), asked.path.clone());
        let request_id = asked.request_id.clone();
        let answer = || DeleteWorktreeResultMessage {
            path: path.clone(),
            request_id: request_id.clone(),
            ..DeleteWorktreeResultMessage::new()
        };
        let refused = |kind: DeleteFailure, why: String| DeleteWorktreeResultMessage {
            error: Some(format!("kept {path}: {why}")),
            reason_kind: Some(kind.as_str().into()),
            ..answer()
        };
        let allowed = access.allows(self, &host, &path).await;
        let opts = DeleteOptions {
            requester: access.profile.clone(),
            close_sessions: asked.close_sessions.unwrap_or_default(),
            ..DeleteOptions::default()
        };
        if let Some((kind, why)) = self.worktree_in_use(&host, &path, &opts).await {
            return refused(kind, why);
        }
        let hidden = || {
            if !self.is_here(&host) {
                "attn saves unfinished changes only for a worktree on this machine"
            } else if access.profile.is_empty() {
                "name the profile whose sessions worked in it with --profile to see and save them"
            } else {
                "only a profile whose sessions worked in it can see and save them"
            }
        };
        let own_alone = !access.profile.is_empty() && self.is_here(&host);
        if !allowed && (own_alone || asked.save_changes.is_some()) {
            return refused(DeleteFailure::Kept, hidden().into());
        }
        let routed = DeleteWorktreeMessage {
            profile: Some(ProfileRef::new(&access.profile)),
            by: Some(attn_protocol::ActorRef::new(by.to_string())),
            ..asked
        };
        let deleted = match self.is_here(&host) {
            true => Ok(self.delete_worktree_here(routed).await),
            false => self
                .call(&CancelCtx::background(), routed)
                .await
                .map_err(|err| err.to_string()),
        };
        let mut result = deleted.unwrap_or_else(|err| DeleteWorktreeResultMessage {
            error: Some(err),
            ..answer()
        });
        if !allowed && result.unsaved.take().is_some() {
            result.error = Some(format!("{}; {}", text(&result.error), hidden()));
        }
        result.request_id = request_id;
        result
    }

    pub async fn delete_worktree_here(
        self: &Arc<Self>,
        asked: DeleteWorktreeMessage,
    ) -> DeleteWorktreeResultMessage {
        let mut opts = DeleteOptions {
            save_changes: asked.save_changes.unwrap_or_default(),
            requester: profile_named_by_home(profile_asked(&asked.profile)).into_inner(),
            by: asked
                .by
                .map(attn_protocol::ActorRef::into_inner)
                .unwrap_or_default(),
            close_sessions: asked.close_sessions.unwrap_or_default(),
            ..DeleteOptions::default()
        };
        if !opts.save_changes.is_empty() {
            opts.action = "deleted".into();
            opts.reason = "at your request, with its unfinished changes saved to local Git".into();
        }
        let failed = self.do_delete_worktree(&asked.path, &opts).await.err();
        DeleteWorktreeResultMessage {
            path: asked.path,
            success: failed.is_none(),
            error: failed.as_ref().map(|failed| failed.err.to_string()),
            reason_kind: failed.as_ref().map(|failed| failed.kind.as_str().into()),
            unsaved: (failed.as_ref())
                .and_then(|failed| failed.unsaved.as_deref())
                .map(unsaved_preview),
            ..DeleteWorktreeResultMessage::new()
        }
    }
}
