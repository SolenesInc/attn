use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::setting::{
    IDLE_WORKTREE_CLEANUP_ENABLED, WORKTREE_CLEANUP_IDLE_DAYS, WORKTREE_SWEEP_DIRTY_ENABLED,
    WORKTREE_SWEEP_ENABLED, parse_bool,
};
use attn_git::checkout_coordinator::{CheckoutKey, LeaseKind};
use attn_git::git::WorktreeState;
use attn_git::git_executor::GitLane;
use attn_git::worktree_maintenance::{CLEANUP_PREEMPTED, CleanupProtection, SweepLease};
use attn_git::{Error, Result, disk};
use attn_machine::jobs;
use attn_machine::jobs::{HandlerConfig, Job};
use attn_protocol::{
    WebSocketEvent, WorktreeCheckout, WorktreeSeedOwners, WorktreeSeedOwnersMessage,
    WorktreeSweepEntry,
};
use attn_rt::bus::Event;
use attn_rt::golang::{parse_duration, rfc3339_local};
use attn_rt::{CancelCtx, CtxError, files};
use attn_store::worktree_verdict::{SweepContext, SweepVerdict, cheap_verdict, verdict};
use attn_store::*;
use serde::{Deserialize, Serialize};

use crate::prelude::*;
use crate::worktree_registry::{
    RepositoryFacts, WORKTREE_DELETED, observe_worktree, worktree_state_changed,
};
use attnd_base::repositories::error_of;
use attnd_base::repositories::worktree::DeleteOptions;
use attnd_base::repositories::worktree_saved::{Removal, RemovalFailure};
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

pub const SWEEP_KIND: &str = "worktree_sweep";

pub const WORKTREE_SWEPT: &str = "worktree.swept";

const GARDEN_UNREADABLE_REASON: &str =
    "the home's Garden could not be read, so nothing here is decided";

const REPOSITORY_GONE_REASON: &str = "its repository folder is gone; attn tracks the repository again when you create a worktree there";

const REPOSITORY_UNREFRESHED_REASON: &str =
    "the repository could not be refreshed, so nothing here is decided";

pub const SWEEP_OFF_REASON: &str =
    "eligible now; the sweep is off (Settings › Files and locations › Worktree sweep)";

const DEFAULT_IDLE_DAYS: u64 = 14;

const MAX_IDLE_DAYS: u64 = 365;

const DEFAULT_INTERVAL: Duration = Duration::from_secs(60 * 60);

// Go's own number.
const TIMEOUT: Duration = Duration::from_mins(30);

const DAY_SECONDS: u64 = 24 * 60 * 60;

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        timeout: TIMEOUT,
        ..HandlerConfig::default()
    };
    let every = |_: &Daemon| Some(interval());
    f.cron(
        SWEEP_KIND,
        Runs::Everywhere,
        every,
        config,
        |d, ctx, _: Job| async move {
            let (counts, swept) = d.sweep_worktrees(&ctx).await;
            swept.map_err(|err| err.to_string())?;
            jobs::encode(&counts)
        },
    );
    f.projections.on([WORKTREE_SWEPT], |d, event| async move {
        let envelope: WorktreeSweptPayload = event.decode().unwrap_or_default();
        let entry = match envelope.entry {
            Some(entry) => Some(entry),
            None => d.decode_fact(&event),
        };
        let Some(entry) = entry else { return };
        let profiles = match envelope.profiles {
            named if named.is_empty() => d.owners_of(&entry.path, &entry.main_repo).await,
            named => named,
        };
        let swept = WebSocketEvent {
            event: "worktree_swept".into(),
            sweep_entry: Some(entry),
            ..WebSocketEvent::default()
        };
        d.project_worktree_message(profiles, &swept).await;
    });
}

pub fn interval() -> Duration {
    let set = std::env::var("ATTN_WORKTREE_SWEEP_INTERVAL").unwrap_or_default();
    let set = parse_duration(set.trim()).filter(|every| !every.is_zero());
    set.unwrap_or(DEFAULT_INTERVAL)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorktreeSweptPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<WorktreeSweepEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
}

/// What a sweep did, also when it was cut short.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SweepCounts {
    pub refreshed: usize,
    pub removed: usize,
    pub kept: usize,
}

struct Candidate<'a> {
    repo: &'a str,
    state: WorktreeState,
}

fn ended(ctx: &CancelCtx) -> Result<()> {
    ctx.err().map_or(Ok(()), |err| Err(Error::ended(err)))
}

pub fn wire_sweep_entry(entry: WorktreeSweepLogEntry) -> WorktreeSweepEntry {
    WorktreeSweepEntry {
        action: entry.action,
        at: entry.at,
        branch: Some(entry.branch),
        id: entry.id,
        main_repo: entry.main_repo,
        path: entry.path,
        reason: Some(entry.reason),
    }
}

fn log_entry(wt: &Worktree, action: &str, reason: &str) -> WorktreeSweepLogEntry {
    WorktreeSweepLogEntry {
        path: wt.path.clone(),
        main_repo: wt.main_repo.clone(),
        branch: wt.branch.clone(),
        action: action.into(),
        reason: reason.into(),
        ..WorktreeSweepLogEntry::default()
    }
}

#[methods]
impl Daemon {
    pub fn worktree_sweep_idle(&self) -> Duration {
        let days = |text: &str| text.trim().parse::<u64>().ok();
        let forced = std::env::var("ATTN_WORKTREE_SWEEP_IDLE_DAYS").unwrap_or_default();
        let set = || {
            let set = days(&self.setting(&WORKTREE_CLEANUP_IDLE_DAYS));
            set.filter(|days| (1..=MAX_IDLE_DAYS).contains(days))
        };
        let days = days(&forced).or_else(set).unwrap_or(DEFAULT_IDLE_DAYS);
        Duration::from_secs(days * DAY_SECONDS)
    }

    pub fn worktree_sweep_enabled(&self) -> bool {
        parse_bool(&self.setting(&WORKTREE_SWEEP_ENABLED))
    }

    pub fn sweeps_by_policy(&self) -> bool {
        parse_bool(&self.setting(&IDLE_WORKTREE_CLEANUP_ENABLED))
    }

    pub fn sweep_saves_unfinished_changes(&self) -> bool {
        parse_bool(&self.setting(&WORKTREE_SWEEP_DIRTY_ENABLED))
    }

    /// One tick of the hourly job. A sweep that somebody cut short did not fail.
    pub async fn sweep_worktrees(self: &Arc<Self>, ctx: &CancelCtx) -> (SweepCounts, Result<()>) {
        let (counts, swept) = self.run_worktree_sweep(ctx, self.clock.wall()).await;
        self.queue_native_build_cache_prune().await;
        match swept {
            Err(err) if err.ended_by(CLEANUP_PREEMPTED) => (counts, Ok(())),
            swept => (counts, swept),
        }
    }

    pub async fn run_worktree_sweep(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        now: SystemTime,
    ) -> (SweepCounts, Result<()>) {
        let mut counts = SweepCounts::default();
        let lease = self.repositories.maintenance.begin_sweep(ctx).await;
        if self.role.idle_reason().is_some() {
            let preempted = CtxError::Cause(CLEANUP_PREEMPTED.into());
            return (counts, Err(Error::ended(preempted)));
        }
        let swept = self.sweep_pass(&lease, now, &mut counts).await;
        (counts, swept)
    }

    async fn keep_all(&self, repo: &str, reason: &str, counts: &mut SweepCounts) {
        for wt in self.store.worktrees_of_repo(repo).await {
            self.record_sweep_verdict(&wt, SweepVerdict::unknown(reason))
                .await;
            counts.kept += 1;
        }
    }

    async fn sweep_pass(
        self: &Arc<Self>,
        lease: &SweepLease,
        now: SystemTime,
        counts: &mut SweepCounts,
    ) -> Result<()> {
        let ctx = lease.ctx();
        let by_policy = self.sweeps_by_policy();
        let repos = self.store.monitored_worktree_repositories().await;
        let mut candidates: Vec<(&str, Vec<Candidate>)> = Vec::new();
        for repo in &repos {
            ended(ctx)?;
            let looked = repo.clone();
            let looked = files::outside(move |fs| disk::stat(fs, looked)).await;
            if looked.is_err_and(|err| err.not_found()) {
                self.forget_missing_repository(repo, now).await;
                continue;
            }
            let Ok(states) = self.reconcile_worktree_registry(ctx, repo, now).await else {
                ended(ctx)?;
                self.keep_all(repo, REPOSITORY_UNREFRESHED_REASON, counts)
                    .await;
                continue;
            };
            counts.refreshed += 1;
            if by_policy {
                continue;
            }
            let facts = match self.sweep_context(ctx, repo).await {
                Ok(facts) => facts,
                Err(err) => {
                    ended(ctx)?;
                    self.logf(&format!("worktree sweep: {repo}: {err}"));
                    self.keep_all(repo, GARDEN_UNREADABLE_REASON, counts).await;
                    continue;
                }
            };
            let mut of_repo = Vec::new();
            for state in states.into_iter().filter(|state| state.path != *repo) {
                let Some(wt) = self.store.worktree(&state.path).await else {
                    continue;
                };
                let idle = self.worktree_sweep_idle();
                match cheap_verdict(&wt, &state, &facts, now, idle) {
                    Some(verdict) => {
                        self.record_sweep_verdict(&wt, verdict).await;
                        counts.kept += 1;
                    }
                    None => of_repo.push(Candidate { repo, state }),
                }
            }
            if !of_repo.is_empty() {
                candidates.push((repo, of_repo));
            }
        }
        if by_policy {
            self.sweep_by_policy(lease, now, counts).await?;
        }
        for (repo, of_repo) in candidates {
            let facts = match self.repository_facts(ctx, repo, now).await {
                Ok(facts) => facts,
                Err(failed) => {
                    ended(ctx)?;
                    let reason = match failed.stashes {
                        true => REPOSITORY_UNREFRESHED_REASON.into(),
                        false => format!("last refresh failed: {}", failed.err),
                    };
                    for candidate in of_repo {
                        let path = &candidate.state.path;
                        self.record_sweep_refresh_failure(path, &failed.err, &reason)
                            .await;
                        counts.kept += 1;
                    }
                    continue;
                }
            };
            for candidate in of_repo {
                ended(ctx)?;
                self.sweep_candidate(lease, &facts, &candidate, now, counts)
                    .await?;
            }
        }
        if counts.removed > 0 {
            self.logf(&format!(
                "worktree sweep: reclaimed {} worktree(s), kept {}",
                counts.removed, counts.kept
            ));
        }
        Ok(())
    }

    async fn sweep_candidate(
        self: &Arc<Self>,
        lease: &SweepLease,
        facts: &RepositoryFacts,
        candidate: &Candidate<'_>,
        now: SystemTime,
        counts: &mut SweepCounts,
    ) -> Result<()> {
        let ctx = lease.ctx();
        let (repo, state) = (candidate.repo, &candidate.state);
        let path = &state.path[..];
        if self.store.worktree(path).await.is_none() {
            return Ok(());
        }
        let git = &self.repositories.git;
        let seen = git.run(
            ctx,
            observing(GitLane::Deferred),
            |ctx, client| async move { observe_worktree(&ctx, &client, facts, state, now).await },
        );
        let seen = match seen.await {
            Ok(seen) => seen,
            Err(err) => {
                ended(ctx)?;
                let reason = format!("last refresh failed: {err}");
                self.record_sweep_refresh_failure(path, &err, &reason).await;
                counts.kept += 1;
                return Ok(());
            }
        };
        ended(ctx)?;
        self.store
            .record_worktree_observation(path, seen, now)
            .await;
        let Some(mut wt) = self.store.worktree(path).await else {
            return Ok(());
        };
        let current = match self.sweep_context(ctx, repo).await {
            Ok(current) => current,
            Err(err) => {
                ended(ctx)?;
                self.logf(&format!("worktree sweep: {repo}: {err}"));
                let unknown = SweepVerdict::unknown(GARDEN_UNREADABLE_REASON);
                self.record_sweep_verdict(&wt, unknown).await;
                counts.kept += 1;
                return Ok(());
            }
        };
        let verdict = verdict(&wt, &current, now, self.worktree_sweep_idle());
        self.record_sweep_verdict(&wt, verdict.clone()).await;
        if verdict.status != WORKTREE_SWEEP_REMOVED {
            counts.kept += 1;
            return Ok(());
        }
        if !self.worktree_sweep_enabled() {
            let off = SweepVerdict::of(WORKTREE_SWEEP_SCHEDULED, SWEEP_OFF_REASON);
            self.record_sweep_verdict(&wt, off).await;
            counts.kept += 1;
            return Ok(());
        }
        let removal = DeleteOptions {
            action: "removed".into(),
            reason: verdict.reason,
            ..DeleteOptions::default()
        };
        let removed = self.remove_swept(lease, candidate, &mut wt, &removal).await;
        self.settle_swept(removed, &wt, &removal, None, now, counts)
            .await
    }

    /// The last looks before the removal, and the removal, while nothing else may touch the checkout.
    async fn remove_swept(
        self: &Arc<Self>,
        lease: &SweepLease,
        candidate: &Candidate<'_>,
        wt: &mut Worktree,
        removal: &DeleteOptions,
    ) -> Removal<()> {
        let protection = lease.try_automatic_removal()?;
        let ctx = protection.ctx();
        let checkouts = &self.repositories.checkouts;
        let key = CheckoutKey::of(&wt.path, &wt.main_repo, &wt.branch);
        let claimed = checkouts
            .acquire_exclusive(ctx, key, LeaseKind::Removing)
            .await?;
        self.final_git_check(ctx, candidate).await?;
        self.final_protection_check(ctx, candidate).await?;
        self.require_restored_checkout(wt).await?;
        self.save_and_remove_checkout(&protection, wt, removal, claimed)
            .await
            .map(drop)
    }

    /// Records how a removal ended. Only a sweep that was cut short is an error.
    pub(super) async fn settle_swept(
        &self,
        removed: Removal<()>,
        wt: &Worktree,
        removal: &DeleteOptions,
        look_again: Option<Duration>,
        now: SystemTime,
        counts: &mut SweepCounts,
    ) -> Result<()> {
        match removed {
            Ok(()) => {
                self.record_worktree_removal(wt, removal, now).await;
                self.logf(&format!(
                    "worktree sweep: reclaimed {} ({})",
                    wt.path, removal.reason
                ));
                counts.removed += 1;
                return Ok(());
            }
            Err(RemovalFailure::Failed(err)) if err.ended_by(CLEANUP_PREEMPTED) => {
                return Err(err);
            }
            Err(RemovalFailure::Kept(kept)) => {
                let verdict = SweepVerdict {
                    status: kept.sweep_status(),
                    reason: kept.why,
                    at: look_again.map(|after| now + after),
                };
                self.record_sweep_verdict(wt, verdict).await;
            }
            Err(failed) => {
                self.record_swept_worktree_failure(wt, &failed.into_error(), now)
                    .await;
            }
        }
        counts.kept += 1;
        Ok(())
    }

    async fn final_git_check(&self, ctx: &CancelCtx, candidate: &Candidate<'_>) -> Result<()> {
        let wanted = &candidate.state;
        let states = self.list_worktree_states(ctx, GitLane::Interactive, candidate.repo);
        let states = states.await?;
        let found = states.iter().find(|state| state.path == wanted.path);
        let same = found.is_some_and(|state| {
            state.branch == wanted.branch
                && state.head_sha == wanted.head_sha
                && state.detached == wanted.detached
                && !state.locked
                && !state.prunable
        });
        match same {
            true => Ok(()),
            false => Err(Error::new("worktree identity changed before deletion")),
        }
    }

    async fn final_protection_check(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        candidate: &Candidate<'_>,
    ) -> Result<()> {
        let (repo, path) = (candidate.repo, &candidate.state.path);
        let seed_owned = self.seed_owned_worktrees(ctx, repo).await?;
        let wt = self.store.worktree(path).await;
        let live = self.live_sessions_by_worktree(repo).await;
        let free = wt.is_some_and(|wt| !wt.pinned())
            && live.get(path).is_none_or(Vec::is_empty)
            && !seed_owned.contains(path);
        match free {
            true => Ok(()),
            false => Err(Error::new("worktree gained protection before deletion")),
        }
    }

    async fn sweep_context(self: &Arc<Self>, ctx: &CancelCtx, repo: &str) -> Result<SweepContext> {
        Ok(SweepContext {
            seed_owned: self.seed_owned_worktrees(ctx, repo).await?,
            live_sessions: self.live_sessions_by_worktree(repo).await,
            integration: self.stored_integration_branch(repo).await,
        })
    }

    async fn seed_owned_worktrees(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        repo: &str,
    ) -> Result<HashSet<String>> {
        let rows = self.store.worktrees_of_repo(repo).await;
        if rows.is_empty() {
            return Ok(HashSet::new());
        }
        let checkouts = rows.into_iter().map(|row| WorktreeCheckout {
            branch: row.branch,
            path: row.path,
        });
        let asked = WorktreeSeedOwnersMessage {
            main_repo: repo.into(),
            worktrees: checkouts.collect(),
            ..WorktreeSeedOwnersMessage::new()
        };
        let owners = self.call(ctx, asked).await;
        let owners: WorktreeSeedOwners =
            owners.map_err(|err| error_of(err).within("reading the home's Garden"))?;
        Ok(owners.owned_paths.into_iter().collect())
    }

    /// Records why a worktree stays, when that changed.
    pub async fn record_sweep_verdict(&self, wt: &Worktree, verdict: SweepVerdict) {
        if verdict.status == WORKTREE_SWEEP_REMOVED {
            return;
        }
        let at = verdict.at.map(rfc3339_local).unwrap_or_default();
        if wt.sweep_status == verdict.status
            && wt.sweep_reason == verdict.reason
            && wt.sweep_at == at
        {
            return;
        }
        let set = self.store.set_worktree_sweep(
            &wt.path,
            verdict.status,
            &verdict.reason,
            verdict.at,
            worktree_state_changed,
        );
        if set.await.is_some() {
            self.announce_committed().await;
        }
    }

    async fn record_sweep_refresh_failure(&self, path: &str, err: &Error, reason: &str) {
        self.store
            .record_worktree_refresh_error(path, &err.to_string())
            .await;
        if let Some(wt) = self.store.worktree(path).await {
            self.record_sweep_verdict(&wt, SweepVerdict::unknown(reason))
                .await;
        }
    }

    async fn log_swept(
        &self,
        mut entry: WorktreeSweepLogEntry,
        profiles: Vec<String>,
        now: SystemTime,
    ) {
        entry.id = uuid::Uuid::new_v4().to_string();
        let payload = WorktreeSweptPayload {
            entry: Some(wire_sweep_entry(entry.clone())),
            profiles,
        };
        let facts = vec![Event::with_payload(WORKTREE_SWEPT, &entry.path, &payload)];
        self.store
            .append_worktree_sweep_log(entry, now, facts)
            .await;
    }

    async fn record_swept_worktree_failure(&self, wt: &Worktree, err: &Error, now: SystemTime) {
        self.logf(&format!("worktree sweep: removing {}: {err}", wt.path));
        let owners = self.worktree_owner_profiles(&wt.path, "").await;
        let entry = log_entry(wt, "failed", &err.to_string());
        self.log_swept(entry, owners, now).await;
        self.announce_committed().await;
    }

    pub async fn record_worktree_removal(
        &self,
        wt: &Worktree,
        opts: &DeleteOptions,
        now: SystemTime,
    ) {
        let (action, reason) = opts.action_and_reason();
        let owners = self
            .worktree_owner_profiles(&wt.path, &opts.requester)
            .await;
        self.log_swept(log_entry(wt, action, reason), owners, now)
            .await;
        self.announce_committed().await;
    }

    async fn forget_missing_repository(&self, repo: &str, now: SystemTime) {
        self.logf(&format!(
            "worktree sweep: {repo} is gone; no longer tracking it"
        ));
        let repo_owners = self.repo_owner_profiles(repo).await;
        let mut rows = Vec::new();
        for wt in self.store.worktrees_of_repo(repo).await {
            let owners = self.worktree_owner_profiles(&wt.path, "").await;
            rows.push((wt, owners));
        }
        let deleted = rows
            .iter()
            .map(|(wt, _)| Event::new(WORKTREE_DELETED, &wt.path));
        self.store
            .forget_worktree_repository(repo, deleted.collect())
            .await;
        for (wt, owners) in rows {
            let wt = Worktree {
                main_repo: repo.into(),
                ..wt
            };
            let entry = log_entry(&wt, "forgotten", REPOSITORY_GONE_REASON);
            self.log_swept(entry, owners, now).await;
        }
        let whole = Worktree {
            path: repo.into(),
            main_repo: repo.into(),
            ..Worktree::default()
        };
        let entry = log_entry(&whole, "forgotten", REPOSITORY_GONE_REASON);
        self.log_swept(entry, repo_owners, now).await;
        self.announce_committed().await;
    }
}
