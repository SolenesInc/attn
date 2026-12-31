use std::sync::Arc;
use std::time::SystemTime;

use attn_git::checkout::LocalPath;
use attn_git::checkout_coordinator::{canonical, path_at_or_below};
use attn_git::git::expand_path;
use attn_git::{Error, Result};
use attn_machine::jobs::{CRON_KEY, EnqueueOptions, State};
use attn_protocol::{
    ProfileRef, Response, WebSocketEvent, Worktree, WorktreeKeepMessage, WorktreeKeepResult,
    WorktreeListMessage, WorktreeListResult, WorktreeRefreshMessage, WorktreeRefreshResult,
    WorktreeRepository, WorktreeSweepLogMessage, WorktreeSweepLogResult,
};
use attn_rt::golang::filepath::{clean, eval_symlinks};
use attn_rt::golang::{parse_rfc3339, rfc3339};
use attn_rt::receive::{
    Denied, From, Holds, PartError, Recovery, Refusal, Rules, Scope, SocketCaller, Way,
    within_profile_shared,
};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, files};
use attn_store::worktree_verdict::SweepVerdict;
use attn_store::{
    SessionDirectoryUse, WORKTREE_SWEEP_LEAVING, WORKTREE_SWEEP_PINNED, Worktree as WorktreeRow,
};

use crate::prelude::*;
use crate::worktree_registry::{WORKTREE_STATE_CHANGED, wire_worktree, worktree_state_changed};
use crate::worktree_removal_preview::{Decider, own_view};
use crate::worktree_sweep::{SWEEP_KIND, interval, wire_sweep_entry};
use crate::worktree_sweep_start::{SweepStart, merged};
use attnd_api::repositories::worktree_recovery::{of_client_profile, while_connected};
use attnd_base::daemon::command_scope::{profile_asked, profile_named_by_home};
use attnd_base::repositories::worktree_recovery::WorktreeAccess;
use attnd_base::repositories::worktree_surface::normalized;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::repositories::worktree_surface::{SessionDirectories, WorktreeCreators};

const DEFAULT_LIST_LIMIT: i64 = 20;

const MAX_LIST_LIMIT: i64 = 5000;

const LISTED: &str = "worktree_list_result";

const KEPT: &str = "worktree_keep_result";

pub fn register(f: &mut Features) {
    const SERVED: Recovery = Recovery::Served;
    let c = &mut f.commands;
    c.machine(true, Daemon::worktrees_of_this_machine);
    c.machine(false, Daemon::keep_on_this_machine);
    c.app(
        Daemon::answer_worktree_list,
        |_: &Daemon, m: &WorktreeListMessage| match named(&m.machine) {
            None => Way::Holds,
            Some(_) => Way::Beside,
        },
        of_client_profile(|m: &WorktreeListMessage| &m.profile),
        SERVED,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.refuse_worktree_event(client, LISTED, &m.request_id, refusal)
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_worktree_keep,
        |_: &Daemon, m: &WorktreeKeepMessage| match named(&m.machine) {
            None if m.keep => Way::Holds,
            _ => Way::Beside,
        },
        of_kept_worktree(),
        SERVED,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.refuse_worktree_event(client, KEPT, &m.request_id, refusal)
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_worktree_sweep_log,
        Holds,
        own_view(),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::answer_worktree_refresh,
        Holds,
        own_view(),
        SERVED,
        Rules::default(),
    );
    c.socket(
        Daemon::serve_worktree_list,
        of_client_profile(|m: &WorktreeListMessage| &m.profile),
        SERVED,
    );
    c.socket_conn(Daemon::serve_worktree_keep, of_kept_worktree(), SERVED);
    c.socket(Daemon::serve_worktree_sweep_log, own_view(), SERVED);
    c.socket(Daemon::serve_worktree_refresh, own_view(), SERVED);
    f.projections
        .on([WORKTREE_STATE_CHANGED], |d, event| async move {
            let Some(mut worktree) = d.decode_fact::<Worktree>(&event) else {
                return;
            };
            set_next_check(&mut worktree, d.next_sweep().await);
            let profiles = d.owners_of(&worktree.path, &worktree.main_repo).await;
            let changed = WebSocketEvent {
                event: "worktree_state_changed".into(),
                worktrees: Some(vec![worktree]),
                ..WebSocketEvent::default()
            };
            d.project_worktree_message(profiles, &changed).await;
        });
}

fn named(machine: &Option<String>) -> Option<&str> {
    machine.as_deref().filter(|machine| !machine.is_empty())
}

/// The next pass that may remove the worktree: the next one, or the one after `sweep_at` when that is later. What is about
/// to go may go at the next one, because its work may be merged by then.
fn set_next_check(wt: &mut Worktree, next_sweep: Option<SystemTime>) {
    let leaving = wt.sweep_status.as_deref() == Some(WORKTREE_SWEEP_LEAVING);
    let held_until = wt.sweep_at.as_deref().filter(|_| !leaving);
    let held_until = held_until.and_then(parse_rfc3339);
    let pinned = wt.pinned == Some(true);
    wt.next_check_at = next_sweep
        .filter(|_| !pinned)
        .map(|pass| rfc3339(held_until.map_or(pass, |until| pass.max(until))));
}

/// Another machine judges its own worktrees.
fn of_kept_worktree() -> Scope<Daemon, WorktreeKeepMessage> {
    within_profile_shared(|d: &Arc<Daemon>, profile, m: &WorktreeKeepMessage| {
        Box::pin(async move {
            match named(&m.machine) {
                Some(_) => Ok(()),
                None => d.require_worktree_access_in_profile(profile, &m.path).await,
            }
        })
    })
}

#[methods]
impl SessionDirectories {
    pub async fn canonical(&self, raw: &str) -> String {
        let raw = raw.trim();
        if raw.is_empty() {
            return String::new();
        }
        if let Some(known) = self.0.lock().get(raw) {
            return known.clone();
        }
        let named = expand_path(raw);
        let resolved = files::outside(move |fs| eval_symlinks(fs, &named)).await;
        match resolved {
            Ok(resolved) => {
                let path = clean(&resolved);
                self.0.lock().insert(raw.into(), path.clone());
                path
            }
            Err(_) => canonical(raw).await,
        }
    }
}

#[methods]
impl WorktreeCreators {
    pub async fn record(&self, main_repo: &str, path: &str, profile: &str) {
        let profile = profile.trim();
        if profile.is_empty() {
            return;
        }
        let (path, repo) = (normalized(path).await, normalized(main_repo).await);
        let mut creators = self.0.lock();
        if !path.is_empty() {
            creators.by_path.insert(path, profile.into());
        }
        if !repo.is_empty() {
            let owners = creators.by_repo.entry(repo).or_default();
            if !owners.iter().any(|owner| owner == profile) {
                owners.push(profile.into());
            }
        }
    }

    fn of_path(&self, path: &str) -> String {
        let creators = self.0.lock();
        creators.by_path.get(path).cloned().unwrap_or_default()
    }

    fn of_repo(&self, repo: &str) -> Vec<String> {
        let creators = self.0.lock();
        creators.by_repo.get(repo).cloned().unwrap_or_default()
    }
}

#[derive(Default)]
struct Owners(Vec<String>);

impl Owners {
    fn add(&mut self, profile: &str) {
        let profile = profile.trim();
        if !profile.is_empty() && !self.0.iter().any(|owner| owner == profile) {
            self.0.push(profile.into());
        }
    }
}

#[methods]
impl Daemon {
    /// Remembers who made a worktree on this machine. An empty host is this machine.
    pub async fn record_local_worktree_creator(
        &self,
        host: &str,
        main_repo: &str,
        path: &str,
        profile: &str,
    ) {
        if profile.is_empty() || !self.is_here(host) {
            return;
        }
        let known = self.store.worktree(path).await.map(|wt| wt.main_repo);
        let known = known.filter(|repo| !repo.is_empty());
        let repo = known.as_deref().unwrap_or(main_repo);
        let creators = &self.repositories.worktree_creators;
        creators.record(repo, path, profile).await;
    }

    /// The profiles that are told of a worktree. `requester` comes first.
    pub async fn worktree_owner_profiles(&self, path: &str, requester: &str) -> Vec<String> {
        let mut owners = Owners::default();
        owners.add(requester);
        let root = normalized(path).await;
        if root.is_empty() {
            return owners.0;
        }
        owners.add(&self.repositories.worktree_creators.of_path(&root));
        let saved = self
            .store
            .across_profiles(
                "worktree owner discovery collects saved checkout owners across profiles",
            )
            .saved_checkouts_for("", &root, "")
            .await;
        for row in saved.unwrap_or_default() {
            if row.path == root {
                owners.add(&row.owner);
            }
        }
        let uses = self.store.session_directory_uses().await;
        let uses = uses.unwrap_or_default();
        self.add_workers(&mut owners, &uses, &[root]).await;
        owners.0
    }

    pub async fn repo_owner_profiles(&self, repo: &str) -> Vec<String> {
        let mut owners = Owners::default();
        let repo = normalized(repo).await;
        if repo.is_empty() {
            return owners.0;
        }
        let creators = &self.repositories.worktree_creators;
        for profile in creators.of_repo(&repo) {
            owners.add(&profile);
        }
        let mut roots = vec![repo.clone()];
        for wt in self.store.worktrees_of_repo(&repo).await {
            let path = normalized(&wt.path).await;
            owners.add(&creators.of_path(&path));
            roots.push(path);
        }
        let saved = self
            .store
            .across_profiles("repo owner discovery collects saved checkout owners across profiles")
            .saved_checkouts(&repo)
            .await;
        for row in saved.unwrap_or_default() {
            owners.add(&row.owner);
        }
        let uses = self.store.session_directory_uses().await;
        let uses = uses.unwrap_or_default();
        self.add_workers(&mut owners, &uses, &roots).await;
        owners.0
    }

    /// The profiles whose sessions work or worked in one of the folders on this machine.
    async fn add_workers(
        &self,
        owners: &mut Owners,
        uses: &[SessionDirectoryUse],
        roots: &[String],
    ) {
        let directories = &self.repositories.session_directories;
        let within = |dir: &str| roots.iter().any(|root| path_at_or_below(dir, root));
        for of in uses {
            if self.is_here(&of.host) {
                let directory = LocalPath::saved_here(&of.directory, "is_here read its host");
                if within(&directories.canonical(directory.as_str()).await) {
                    owners.add(&of.profile);
                }
            }
        }
        for session in self
            .store
            .across_profiles("worktree owner discovery scans live sessions across all profiles")
            .sessions("")
            .await
        {
            if self.runs_here(&session).await
                && let Some(directory) = self.local_directory(&session).await
                && within(&directories.canonical(directory.as_str()).await)
            {
                owners.add(session.profile_id.as_str());
            }
        }
    }

    pub async fn require_worktree_access_in_profile(
        self: &Arc<Self>,
        profile: &str,
        path: &str,
    ) -> std::result::Result<(), Denied> {
        let access = WorktreeAccess::of(self.life.ctx(), profile);
        if path.trim().is_empty() || access.allows(self, "", path).await {
            return Ok(());
        }
        Err(Denied {
            reason: format!("worktree {path} belongs to another profile"),
            refusal: None,
        })
    }

    /// The profiles of a worktree, else those of its repository.
    pub async fn owners_of(&self, path: &str, main_repo: &str) -> Vec<String> {
        let owners = self.worktree_owner_profiles(path, "").await;
        match owners.is_empty() && !main_repo.is_empty() {
            true => self.repo_owner_profiles(main_repo).await,
            false => owners,
        }
    }

    /// Tells the clients that show one of the profiles, or the only profile there is when nobody is named. An outpost
    /// tells every client.
    pub async fn project_worktree_message(
        &self,
        mut profiles: Vec<String>,
        message: &WebSocketEvent,
    ) {
        let everyone = self.enrollment_status().is_outpost();
        if !everyone && profiles.is_empty() {
            let live = self.store.list_profiles(false).await.unwrap_or_default();
            if let [only] = &live[..] {
                profiles.push(only.id.to_string());
            }
        }
        if everyone {
            self.hub.broadcast_home_wide(|client| {
                self.send_to_client(client, message);
            });
            return;
        }
        for client in self.hub.clients_of_profiles_or_machine_links(&profiles) {
            self.send_to_client(&client, message);
        }
    }

    fn refuse_worktree_event(
        &self,
        client: &Arc<WsClient>,
        event: &str,
        request_id: &Option<String>,
        refusal: &Refusal,
    ) {
        let refused = WebSocketEvent {
            event: event.into(),
            request_id: request_id.clone(),
            success: Some(false),
            error: Some(refusal.reason().into()),
            ..WebSocketEvent::default()
        };
        self.send_to_client(client, &refused);
    }

    async fn answer_worktree_list(self: Arc<Self>, from: From<Self>, m: WorktreeListMessage) {
        let request_id = m.request_id.clone();
        let listed = self.list_worktrees(&from.profile, m).await;
        let mut result = WebSocketEvent {
            event: LISTED.into(),
            request_id,
            success: Some(listed.is_ok()),
            ..WebSocketEvent::default()
        };
        match listed {
            Ok(listed) => result.worktree_list_result = Some(listed),
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn serve_worktree_list(
        self: Arc<Self>,
        from: SocketCaller,
        m: WorktreeListMessage,
    ) -> Response {
        let named = profile_asked(&m.profile);
        let profile = match self.socket_worktree_profile(&from, named).await {
            Err(err) if !named.is_empty() => {
                return Response {
                    error: Some(err.to_string()),
                    ..Response::default()
                };
            }
            profile => profile.unwrap_or_default(),
        };
        match self.list_worktrees(&profile, m).await {
            Ok(listed) => Response {
                ok: true,
                worktree_list_result: Some(listed),
                ..Response::default()
            },
            Err(err) => Response {
                error: Some(err.to_string()),
                ..Response::default()
            },
        }
    }

    async fn answer_worktree_keep(self: Arc<Self>, from: From<Self>, m: WorktreeKeepMessage) {
        let request_id = m.request_id.clone();
        let kept = self.keep_worktree(self.life.ctx(), &from.profile, m).await;
        let mut result = WebSocketEvent {
            event: KEPT.into(),
            request_id,
            success: Some(kept.is_ok()),
            ..WebSocketEvent::default()
        };
        match kept {
            Ok(worktree) => result.worktrees = Some(vec![worktree]),
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn serve_worktree_keep(
        self: Arc<Self>,
        from: SocketCaller,
        m: WorktreeKeepMessage,
        mut conn: Conn,
    ) {
        let profile = self.profile_of_caller(&from).await;
        let kept = while_connected(&self, &mut conn, async |ctx| {
            self.keep_worktree(&ctx, &profile, m).await
        });
        let answer = match kept.await {
            Ok(worktree) => Response {
                ok: true,
                worktree_keep_result: Some(WorktreeKeepResult { worktree }),
                ..Response::default()
            },
            Err(err) => Response {
                error: Some(err.to_string()),
                ..Response::default()
            },
        };
        let _ = conn.send(&answer).await;
    }

    async fn answer_worktree_sweep_log(
        self: Arc<Self>,
        from: From<Self>,
        m: WorktreeSweepLogMessage,
    ) {
        let access = WorktreeAccess::of(self.life.ctx(), &from.profile);
        let main_repo = m.main_repo.unwrap_or_default();
        let read = self.worktree_sweep_log_result(&main_repo, m.limit.unwrap_or_default(), &access);
        let result = WebSocketEvent {
            event: "worktree_sweep_log_result".into(),
            request_id: m.request_id,
            success: Some(true),
            worktree_sweep_log_result: Some(read.await),
            ..WebSocketEvent::default()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn serve_worktree_sweep_log(
        self: Arc<Self>,
        from: SocketCaller,
        m: WorktreeSweepLogMessage,
    ) -> Response {
        let access = WorktreeAccess::of(self.life.ctx(), &self.profile_of_caller(&from).await);
        let main_repo = m.main_repo.unwrap_or_default();
        let read = self.worktree_sweep_log_result(&main_repo, m.limit.unwrap_or_default(), &access);
        Response {
            ok: true,
            worktree_sweep_log_result: Some(read.await),
            ..Response::default()
        }
    }

    async fn answer_worktree_refresh(self: Arc<Self>, from: From<Self>, m: WorktreeRefreshMessage) {
        let result = WebSocketEvent {
            event: "worktree_refresh_result".into(),
            request_id: m.request_id,
            success: Some(self.queue_worktree_refresh().await),
            ..WebSocketEvent::default()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn serve_worktree_refresh(
        self: Arc<Self>,
        _: SocketCaller,
        _: WorktreeRefreshMessage,
    ) -> Response {
        let queued = self.queue_worktree_refresh().await;
        Response {
            ok: true,
            worktree_refresh_result: Some(WorktreeRefreshResult { queued }),
            ..Response::default()
        }
    }

    /// What the profile may see of the worktrees of the machine that the message names, or of this one.
    async fn list_worktrees(
        self: &Arc<Self>,
        profile: &str,
        m: WorktreeListMessage,
    ) -> std::result::Result<WorktreeListResult, PartError> {
        if named(&m.machine).is_some() {
            let asked = WorktreeListMessage {
                profile: Some(ProfileRef::new(profile)),
                ..m
            };
            return self.call(self.life.ctx(), asked).await;
        }
        let access = WorktreeAccess::of(self.life.ctx(), profile);
        let main_repo = m.main_repo.unwrap_or_default();
        let listed = self.worktree_list_result(&main_repo, m.limit.unwrap_or_default(), &access);
        Ok(listed.await)
    }

    async fn keep_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        m: WorktreeKeepMessage,
    ) -> std::result::Result<Worktree, PartError> {
        if named(&m.machine).is_none() {
            return Ok(self.set_worktree_keep(ctx, &m.path, m.keep).await?);
        }
        let asked = WorktreeKeepMessage {
            profile: Some(ProfileRef::new(profile)),
            ..m
        };
        let kept: WorktreeKeepResult = self.call(ctx, asked).await?;
        Ok(kept.worktree)
    }

    async fn worktrees_of_this_machine(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: WorktreeListMessage,
    ) -> std::result::Result<WorktreeListResult, PartError> {
        let access = self.access_of_named(&ctx, m.profile).await?;
        let main_repo = m.main_repo.unwrap_or_default();
        let listed = self.worktree_list_result(&main_repo, m.limit.unwrap_or_default(), &access);
        Ok(listed.await)
    }

    async fn keep_on_this_machine(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: WorktreeKeepMessage,
    ) -> std::result::Result<WorktreeKeepResult, PartError> {
        let access = self.access_of_named(&ctx, m.profile).await?;
        if !access.allows(&self, "", &m.path).await {
            return Err(format!("worktree {} belongs to another profile", m.path).into());
        }
        let worktree = self.set_worktree_keep(&ctx, &m.path, m.keep).await?;
        Ok(WorktreeKeepResult { worktree })
    }

    /// Refuses when no profile is named, and when nobody can say which profiles worked where.
    async fn access_of_named(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: Option<ProfileRef>,
    ) -> std::result::Result<WorktreeAccess, PartError> {
        let Some(profile) = profile.filter(|profile| !profile.is_empty()) else {
            return Err("a request for a machine's worktrees names the profile that asks".into());
        };
        let access = WorktreeAccess::of(ctx, profile_named_by_home(&profile).as_str());
        access.worked(self).await?;
        Ok(access)
    }

    pub async fn worktree_list_result(
        self: &Arc<Self>,
        main_repo: &str,
        limit: i64,
        access: &WorktreeAccess,
    ) -> WorktreeListResult {
        let limit = match limit {
            ..=0 => MAX_LIST_LIMIT,
            limit => limit.min(MAX_LIST_LIMIT),
        };
        let main_repo = match main_repo {
            "" => String::new(),
            repo => canonical(repo).await,
        };
        let mut rows = match main_repo.as_str() {
            "" => self.store.worktrees().await,
            repo => self.store.worktrees_of_repo(repo).await,
        };
        if !access.profile.is_empty() {
            let mut allowed = Vec::with_capacity(rows.len());
            for row in rows {
                if access.allows(self, "", &row.path).await {
                    allowed.push(row);
                }
            }
            rows = allowed;
        }
        let omitted = rows.len().saturating_sub(limit as usize) as i64;
        rows.truncate(limit as usize);
        let saved = self.saved_worktrees(&main_repo, access).await;
        let mut result = WorktreeListResult {
            omitted,
            saved: (!saved.is_empty()).then_some(saved),
            ..WorktreeListResult::default()
        };
        let next_sweep = self.next_sweep().await;
        for row in &rows {
            let mut listed = wire_worktree(row);
            set_next_check(&mut listed, next_sweep);
            result.worktrees.push(listed);
            let listed = &mut result.repositories;
            if listed.iter().any(|repo| repo.main_repo == row.main_repo) {
                continue;
            }
            let branch = self.store.repo_integration_branch(&row.main_repo).await;
            let (branch, source) = branch.map(|found| (found.branch, found.source)).unzip();
            listed.push(WorktreeRepository {
                main_repo: row.main_repo.clone(),
                integration_branch: branch,
                integration_source: source,
            });
        }
        result
    }

    /// Pins a worktree, so that no sweep takes it, or lets go of it.
    pub async fn set_worktree_keep(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        path: &str,
        keep: bool,
    ) -> Result<Worktree> {
        let maintenance = &self.repositories.maintenance;
        let _protection = maintenance.protect_from_automatic_cleanup(ctx).await;
        let path = &canonical(path).await;
        let not_found = || Error::new(format!("worktree not found in registry: {path}"));
        let row = self.store.worktree(path).await.ok_or_else(not_found)?;
        let verdict = match keep {
            true => SweepVerdict::of(WORKTREE_SWEEP_PINNED, "kept forever by you"),
            false => self.verdict_without_pin(ctx, row).await,
        };
        let now = self.clock.wall();
        if !self.store.set_worktree_pin(path, keep, now).await {
            return Err(not_found());
        }
        let set = self.store.set_worktree_sweep(
            path,
            verdict.status,
            &verdict.reason,
            verdict.at,
            worktree_state_changed,
        );
        let wt = set.await.ok_or_else(not_found)?;
        self.announce_committed().await;
        let mut wt = wire_worktree(&wt);
        set_next_check(&mut wt, self.next_sweep().await);
        Ok(wt)
    }

    /// What the sweep would say of the worktree if nobody had pinned it: that it is about to go, while the user has time to
    /// keep it, or else nothing before the next pass.
    async fn verdict_without_pin(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: WorktreeRow,
    ) -> SweepVerdict {
        let undecided = SweepVerdict::unknown("unpinned; the next sweep decides");
        if !self.worktree_sweep_enabled() {
            return undecided;
        }
        let SweepStart::Waits { hold, until } = self.sweep_start(ctx).await else {
            return undecided;
        };
        let row = WorktreeRow {
            pinned_at: String::new(),
            ..row
        };
        let nobody = WorktreeAccess::of(ctx, "");
        let decider = Decider::Preview {
            access: &nobody,
            progress: &|_| {},
            save_unfinished: self.sweep_saves_unfinished_changes(),
        };
        match !merged(&row) && self.may_go_now(ctx, &row, &decider).await {
            true => SweepVerdict {
                status: hold.status,
                reason: hold.why,
                at: Some(until),
            },
            false => undecided,
        }
    }

    pub async fn worktree_sweep_log_result(
        self: &Arc<Self>,
        main_repo: &str,
        limit: i64,
        access: &WorktreeAccess,
    ) -> WorktreeSweepLogResult {
        let limit = match limit {
            ..=0 => DEFAULT_LIST_LIMIT,
            limit => limit.min(MAX_LIST_LIMIT),
        };
        let everyone = access.profile.is_empty();
        let read = if everyone { limit } else { MAX_LIST_LIMIT };
        let (mut entries, mut omitted) = self.store.worktree_sweep_log(main_repo, read).await;
        if !everyone {
            let mut allowed = Vec::with_capacity(entries.len());
            for entry in entries {
                if access.allows_sweep_path(self, &entry.path).await {
                    allowed.push(entry);
                }
            }
            omitted += allowed.len().saturating_sub(limit as usize) as i64;
            allowed.truncate(limit as usize);
            entries = allowed;
        }
        WorktreeSweepLogResult {
            entries: entries.into_iter().map(wire_sweep_entry).collect(),
            omitted,
        }
    }

    /// When the hourly sweep runs next. A sweep that runs now is followed by one after the interval.
    async fn next_sweep(&self) -> Option<SystemTime> {
        let entry = self.jobs.runner()?.cron_entry(SWEEP_KIND).await.ok()??;
        Some(match entry.state {
            State::Running => self.clock.wall() + interval(),
            _ => entry.scheduled_at,
        })
    }

    /// Asks for a pass of the sweep now.
    pub async fn queue_worktree_refresh(&self) -> bool {
        let Some(jobs) = self.jobs.runner() else {
            return false;
        };
        let options = EnqueueOptions {
            unique_key: CRON_KEY.into(),
            run_now: true,
            ..EnqueueOptions::default()
        };
        let queued = jobs.enqueue(SWEEP_KIND, options).await;
        if let Err(err) = &queued {
            self.logf(&format!("worktree refresh: queueing a pass: {err}"));
        }
        queued.is_ok()
    }
}
