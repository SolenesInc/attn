use std::collections::HashMap;
use std::sync::Arc;

use attn_git::git::expand_path;
use attn_git::{Error, Result};
use attn_machine::jobs::{CRON_KEY, EnqueueOptions};
use attn_protocol::{
    Response, WebSocketEvent, Worktree, WorktreeKeepMessage, WorktreeKeepResult,
    WorktreeListMessage, WorktreeListResult, WorktreeRefreshMessage, WorktreeRefreshResult,
    WorktreeRepository, WorktreeSweepLogMessage, WorktreeSweepLogResult,
};
use attn_rt::golang::filepath::{clean, eval_symlinks};
use attn_rt::golang::quote;
use attn_rt::receive::{
    Denied, From, Holds, Recovery, Refusal, Rules, Scope, SocketCaller, within_profile_shared,
};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, files};
use attn_store::{SessionDirectoryUse, StoreError, WORKTREE_SWEEP_PINNED, WORKTREE_SWEEP_UNKNOWN};
use parking_lot::Mutex;

use super::checkout_coordinator::{canonical, path_at_or_below};
use super::worktree_recovery::{WorktreeAccess, of_client_profile, while_connected};
use super::worktree_registry::{WORKTREE_STATE_CHANGED, wire_worktree};
use super::worktree_removal_preview::own_view;
use super::worktree_sweep::{SWEEP_KIND, wire_sweep_entry};
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

const DEFAULT_LIST_LIMIT: i64 = 20;
const MAX_LIST_LIMIT: i64 = 5000;
const LISTED: &str = "worktree_list_result";
const KEPT: &str = "worktree_keep_result";

pub fn register(f: &mut Features) {
    const SERVED: Recovery = Recovery::Served;
    let c = &mut f.commands;
    c.app(
        Daemon::answer_worktree_list,
        Holds,
        of_client_profile(|m: &WorktreeListMessage| m.profile.as_deref()),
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
        Holds,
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
        of_client_profile(|m: &WorktreeListMessage| m.profile.as_deref()),
        SERVED,
    );
    c.socket_conn(Daemon::serve_worktree_keep, of_kept_worktree(), SERVED);
    c.socket(Daemon::serve_worktree_sweep_log, own_view(), SERVED);
    c.socket(Daemon::serve_worktree_refresh, own_view(), SERVED);
    f.projections
        .on([WORKTREE_STATE_CHANGED], |d, event| async move {
            let Some(worktree) = d.decode_fact::<Worktree>(&event) else {
                return;
            };
            let profiles = d.owners_of(&worktree.path, &worktree.main_repo).await;
            let changed = WebSocketEvent {
                event: "worktree_state_changed".into(),
                worktrees: Some(vec![worktree]),
                ..WebSocketEvent::default()
            };
            d.project_worktree_message(profiles, &changed).await;
        });
    f.profile_deleted(|d, profile| async move {
        d.repositories.worktree_creators.forget_profile(&profile);
        d.hand_over_saved_worktrees(&profile).await;
    });
}

fn of_kept_worktree() -> Scope<Daemon, WorktreeKeepMessage> {
    within_profile_shared(|d: &Arc<Daemon>, profile, m: &WorktreeKeepMessage| {
        Box::pin(d.require_worktree_access_in_profile(profile, &m.path))
    })
}

/// Go's machine.normalize for this machine: "" for nothing.
pub async fn normalized(path: &str) -> String {
    match path.trim() {
        "" => String::new(),
        path => canonical(path).await,
    }
}

/// Where the folders that sessions worked in really are. One that is not there is asked for again each time.
#[derive(Default)]
pub struct SessionDirectories(Mutex<HashMap<String, String>>);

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

/// The profiles that made worktrees since the daemon started.
#[derive(Default)]
pub struct WorktreeCreators(Mutex<Creators>);

#[derive(Default)]
struct Creators {
    by_path: HashMap<String, String>,
    by_repo: HashMap<String, Vec<String>>,
}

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

    pub fn forget_profile(&self, profile: &str) {
        let mut creators = self.0.lock();
        creators.by_path.retain(|_, owner| owner != profile);
        creators.by_repo.retain(|_, owners| {
            owners.retain(|owner| owner != profile);
            !owners.is_empty()
        });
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
        let saved = self.store.saved_checkouts_for("", &root, "").await;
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

    /// Gives the saved worktrees of a deleted profile to the only other profile that worked there, or to nobody when
    /// several did.
    async fn hand_over_saved_worktrees(&self, deleted: &str) {
        let handed = async {
            let failed = |doing: &str, err: StoreError| format!("{doing}: {err}");
            let mut rows = self
                .store
                .saved_checkouts("")
                .await
                .map_err(|err| failed("list saved checkouts", err))?;
            rows.retain(|row| row.owner == deleted);
            if rows.is_empty() {
                return Ok(());
            }
            let live = self
                .store
                .list_profiles(false)
                .await
                .map_err(|err| failed("list live profiles for saved checkouts", err))?;
            let uses =
                self.store.session_directory_uses().await.map_err(|err| {
                    failed("read session directory uses for saved checkouts", err)
                })?;
            for row in rows {
                let mut workers = Owners::default();
                let root = normalized(&row.path).await;
                self.add_workers(&mut workers, &uses, &[root]).await;
                let mut heirs = workers.0;
                heirs.retain(|id| id != deleted && live.iter().any(|profile| profile.id == *id));
                let heir = match &heirs[..] {
                    [] => continue,
                    [only] => only,
                    _ => "",
                };
                let (generation, now) = (&row.generation, self.clock.wall());
                let given = self.store.set_saved_checkout_owner(generation, heir, now);
                if let Err(err) = given.await {
                    self.logf(&format!(
                        "delete profile {deleted}: reassign saved checkout {generation} to {}: {err}",
                        quote(heir)
                    ));
                }
            }
            Ok::<(), String>(())
        };
        if let Err(err) = handed.await {
            self.logf(&format!("delete profile {deleted}: {err}"));
        }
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
        let saved = self.store.saved_checkouts(&repo).await;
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
            if self.is_here(&of.host) && within(&directories.canonical(&of.directory).await) {
                owners.add(&of.profile);
            }
        }
        for session in self.store.sessions("").await {
            if self.runs_here(&session).await {
                let directory = self.local_directory(&session).await;
                if within(&directories.canonical(&directory).await) {
                    owners.add(&session.profile_id);
                }
            }
        }
    }
}

impl Daemon {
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
                profiles.push(only.id.clone());
            }
        }
        for client in self.hub.clients() {
            if everyone || profiles.contains(&client.selected_profile()) {
                self.send_to_client(&client, message);
            }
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
        let access = WorktreeAccess::of(self.life.ctx(), &from.profile);
        let main_repo = m.main_repo.unwrap_or_default();
        let listed = self.worktree_list_result(&main_repo, m.limit.unwrap_or_default(), &access);
        let result = WebSocketEvent {
            event: LISTED.into(),
            request_id: m.request_id,
            success: Some(true),
            worktree_list_result: Some(listed.await),
            ..WebSocketEvent::default()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn serve_worktree_list(
        self: Arc<Self>,
        from: SocketCaller,
        m: WorktreeListMessage,
    ) -> Response {
        let named = m.profile.as_deref().unwrap_or_default();
        let profile = match self.socket_worktree_profile(&from, Some(named)).await {
            Err(err) if !named.is_empty() => {
                return Response {
                    error: Some(err.to_string()),
                    ..Response::default()
                };
            }
            profile => profile.unwrap_or_default(),
        };
        let access = WorktreeAccess::of(self.life.ctx(), &profile);
        let main_repo = m.main_repo.unwrap_or_default();
        let listed = self.worktree_list_result(&main_repo, m.limit.unwrap_or_default(), &access);
        Response {
            ok: true,
            worktree_list_result: Some(listed.await),
            ..Response::default()
        }
    }

    async fn answer_worktree_keep(self: Arc<Self>, from: From<Self>, m: WorktreeKeepMessage) {
        let kept = self
            .set_worktree_keep(self.life.ctx(), &m.path, m.keep)
            .await;
        let mut result = WebSocketEvent {
            event: KEPT.into(),
            request_id: m.request_id,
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
        _: SocketCaller,
        m: WorktreeKeepMessage,
        mut conn: Conn,
    ) {
        let kept = while_connected(&self, &mut conn, async |ctx| {
            self.set_worktree_keep(&ctx, &m.path, m.keep).await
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
        for row in &rows {
            result.worktrees.push(wire_worktree(row));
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
        &self,
        ctx: &CancelCtx,
        path: &str,
        keep: bool,
    ) -> Result<Worktree> {
        let maintenance = &self.repositories.maintenance;
        let _protection = maintenance.protect_from_automatic_cleanup(ctx).await;
        let path = &canonical(path).await;
        let not_found = || Error::new(format!("worktree not found in registry: {path}"));
        let now = self.clock.wall();
        if !self.store.set_worktree_pin(path, keep, now).await
            || self.store.worktree(path).await.is_none()
        {
            return Err(not_found());
        }
        let (status, reason) = match keep {
            true => (WORKTREE_SWEEP_PINNED, "kept forever by you"),
            false => (WORKTREE_SWEEP_UNKNOWN, "unpinned; the next sweep decides"),
        };
        self.store
            .set_worktree_sweep(path, status, reason, None)
            .await;
        let wt = self.store.worktree(path).await.ok_or_else(not_found)?;
        self.publish_worktree_state(&wt).await;
        Ok(wire_worktree(&wt))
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
