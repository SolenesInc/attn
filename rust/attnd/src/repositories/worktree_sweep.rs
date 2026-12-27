use std::collections::{HashMap, HashSet};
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
use attn_machine::jobs::{self, HandlerConfig, Job};
use attn_protocol::{
    WebSocketEvent, WorktreeCheckout, WorktreeSeedOwners, WorktreeSeedOwnersMessage,
    WorktreeSweepEntry,
};
use attn_rt::bus::Event;
use attn_rt::golang::{parse_duration, parse_rfc3339, rfc3339_local};
use attn_rt::{CancelCtx, CtxError, files};
use attn_store::*;
use serde::{Deserialize, Serialize};

use super::error_of;
use super::worktree::DeleteOptions;
use super::worktree_registry::{RepositoryFacts, WORKTREE_DELETED, observe_worktree};
use super::worktree_saved::{Removal, RemovalFailure};
use super::worktree_unrecoverable::observing;
use crate::daemon::{Daemon, Features, Runs};

pub const SWEEP_KIND: &str = "worktree_sweep";
pub const WORKTREE_SWEPT: &str = "worktree.swept";
const GARDEN_UNREADABLE_REASON: &str =
    "the home's Garden could not be read, so nothing here is decided";
const REPOSITORY_GONE_REASON: &str = "its repository folder is gone; attn tracks the repository again when you create a worktree there";
const REPOSITORY_UNREFRESHED_REASON: &str =
    "the repository could not be refreshed, so nothing here is decided";
const SWEEP_OFF_REASON: &str =
    "eligible now; the sweep is off (Settings › Files and locations › Worktree sweep)";
const DEFAULT_IDLE_DAYS: u64 = 14;
const MAX_IDLE_DAYS: u64 = 365;

pub const OPEN_SEED_REASON: &str = "an open seed points at it";
const STALE_REASON: &str =
    "git still lists it but the directory is gone; delete the row to drop the record";
const PINNED_REASON: &str = "kept forever by you";

const DEFAULT_INTERVAL: Duration = Duration::from_secs(60 * 60);
// Go's own number.
const TIMEOUT: Duration = Duration::from_mins(30);
const DAY_SECONDS: i64 = 24 * 60 * 60;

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

/// What holds worktrees of one repository, by their paths.
#[derive(Default)]
pub struct SweepContext {
    pub live_sessions: HashMap<String, Vec<String>>,
    pub seed_owned: HashSet<String>,
    /// Empty when it is not known.
    pub integration: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepVerdict {
    pub status: &'static str,
    pub reason: String,
    /// When it may go, or when to look again.
    pub at: Option<SystemTime>,
}

impl SweepVerdict {
    pub fn of(status: &'static str, reason: impl Into<String>) -> SweepVerdict {
        SweepVerdict {
            status,
            reason: reason.into(),
            at: None,
        }
    }

    /// Nothing is decided.
    pub fn unknown(reason: impl Into<String>) -> SweepVerdict {
        SweepVerdict::of("", reason)
    }
}

/// Go's int(now.Sub(since).Hours()/24), which rounds towards nothing.
fn whole_days(now: SystemTime, since: SystemTime) -> i64 {
    match now.duration_since(since) {
        Ok(past) => past.as_secs() as i64 / DAY_SECONDS,
        Err(ahead) => -(ahead.duration().as_secs() as i64 / DAY_SECONDS),
    }
}

fn days(idle: Duration) -> i64 {
    idle.as_secs() as i64 / DAY_SECONDS
}

fn held(wt: &Worktree, facts: &SweepContext) -> Option<SweepVerdict> {
    if wt.pinned() {
        return Some(SweepVerdict::of(WORKTREE_SWEEP_PINNED, PINNED_REASON));
    }
    let sessions = facts.live_sessions.get(&wt.path);
    if let Some(sessions) = sessions.filter(|sessions| !sessions.is_empty()) {
        let reason = format!("{} is running in it", sessions.join(", "));
        return Some(SweepVerdict::of(WORKTREE_SWEEP_KEPT_LIVE_SESSION, reason));
    }
    (facts.seed_owned.contains(&wt.path))
        .then(|| SweepVerdict::of(WORKTREE_SWEEP_KEPT_OPEN_SEED, OPEN_SEED_REASON))
}

/// A verdict that needs no look into the worktree, or None when it takes one.
pub fn cheap_verdict(
    wt: &Worktree,
    state: &WorktreeState,
    facts: &SweepContext,
    now: SystemTime,
    idle_for: Duration,
) -> Option<SweepVerdict> {
    if state.prunable {
        return Some(SweepVerdict::of(WORKTREE_SWEEP_KEPT_STALE, STALE_REASON));
    }
    if state.locked {
        let reason = "git reports the worktree locked, so this pass leaves it alone";
        return Some(SweepVerdict::unknown(reason));
    }
    if let Some(held) = held(wt, facts) {
        return Some(held);
    }
    let floor = wt.created_at.max(parse_rfc3339(&wt.last_activity_at))?;
    (now < floor + idle_for).then(|| SweepVerdict {
        status: WORKTREE_SWEEP_SCHEDULED,
        reason: format!(
            "too young for deep inspection; age floor is {} of {} days",
            whole_days(now, floor),
            days(idle_for)
        ),
        at: Some(floor + idle_for),
    })
}

/// What the sweep does with a worktree that it has looked into. The status "removed" says that it may go.
pub fn verdict(
    wt: &Worktree,
    facts: &SweepContext,
    now: SystemTime,
    idle_for: Duration,
) -> SweepVerdict {
    if wt.prunable {
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_STALE, STALE_REASON);
    }
    if let Some(held) = held(wt, facts) {
        return held;
    }
    if wt.observed_at.is_empty() {
        return SweepVerdict::unknown("not refreshed yet");
    }
    if !wt.refresh_error.is_empty() {
        return SweepVerdict::unknown(format!("last refresh failed: {}", wt.refresh_error));
    }
    if wt.dirty {
        let reason = format!("{} uncommitted or untracked file(s)", wt.dirty_files);
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_DIRTY, reason);
    }
    if wt.stashes > 0 {
        let entries = if wt.stashes == 1 { "entry" } else { "entries" };
        let reason = format!("{} stash {entries} on {}", wt.stashes, wt.branch);
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_DIRTY, reason);
    }
    let base = match facts.integration.as_str() {
        "" => "the integration branch",
        base => base,
    };
    if wt.detached && wt.merged_signal != MERGED_SIGNAL_ANCESTOR {
        let reason = format!(
            "detached HEAD at {} is not on {base}, so its commits are on no branch",
            short_sha(&wt.head_sha)
        );
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_DETACHED, reason);
    }
    if wt.merged_signal.is_empty() {
        let reason = format!("no merged signal for {} against {base}", wt.branch);
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_UNMERGED, reason);
    }
    if wt.unpushed > 0 {
        let reason = format!(
            "{} commit(s) on {} the merge does not account for",
            wt.unpushed, wt.branch
        );
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_UNPUSHED, reason);
    }
    let Some(last_activity) = parse_rfc3339(&wt.last_activity_at) else {
        return SweepVerdict::unknown("no activity date observed yet");
    };
    let last_activity = wt
        .created_at
        .map_or(last_activity, |at| at.max(last_activity));
    let idle = whole_days(now, last_activity);
    let eligible = last_activity + idle_for;
    if now < eligible {
        return SweepVerdict {
            status: WORKTREE_SWEEP_SCHEDULED,
            reason: format!("merged and clean; idle {idle} of {} days", days(idle_for)),
            at: Some(eligible),
        };
    }
    SweepVerdict {
        status: WORKTREE_SWEEP_REMOVED,
        reason: format!("merged ({}) and clean, idle {idle} days", wt.merged_signal),
        at: Some(now),
    }
}

fn short_sha(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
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

impl Daemon {
    pub fn worktree_sweep_idle(&self) -> Duration {
        let days = |text: &str| text.trim().parse::<u64>().ok();
        let forced = std::env::var("ATTN_WORKTREE_SWEEP_IDLE_DAYS").unwrap_or_default();
        let set = || {
            let set = days(&self.setting(&WORKTREE_CLEANUP_IDLE_DAYS));
            set.filter(|days| (1..=MAX_IDLE_DAYS).contains(days))
        };
        let days = days(&forced).or_else(set).unwrap_or(DEFAULT_IDLE_DAYS);
        Duration::from_secs(days * DAY_SECONDS as u64)
    }

    pub fn worktree_sweep_enabled(&self) -> bool {
        parse_bool(&self.setting(&WORKTREE_SWEEP_ENABLED))
    }

    pub fn sweeps_by_policy(&self) -> bool {
        parse_bool(&self.setting(&IDLE_WORKTREE_CLEANUP_ENABLED)) && self.role.active()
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
        self.store
            .set_worktree_sweep(&wt.path, verdict.status, &verdict.reason, verdict.at)
            .await;
        if let Some(fresh) = self.store.worktree(&wt.path).await {
            self.publish_worktree_state(&fresh).await;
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

    /// The fact of what the sweep log now says.
    async fn swept(
        &self,
        mut entry: WorktreeSweepLogEntry,
        profiles: Vec<String>,
        now: SystemTime,
    ) -> Event {
        entry.id = self
            .store
            .append_worktree_sweep_log(entry.clone(), now)
            .await;
        let path = entry.path.clone();
        let payload = WorktreeSweptPayload {
            entry: Some(wire_sweep_entry(entry)),
            profiles,
        };
        Event::with_payload(WORKTREE_SWEPT, &path, &payload)
    }

    async fn record_swept_worktree_failure(&self, wt: &Worktree, err: &Error, now: SystemTime) {
        self.logf(&format!("worktree sweep: removing {}: {err}", wt.path));
        let owners = self.worktree_owner_profiles(&wt.path, "").await;
        let entry = log_entry(wt, "failed", &err.to_string());
        let swept = self.swept(entry, owners, now).await;
        self.publish_facts(vec![swept]).await;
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
        let swept = self.swept(log_entry(wt, action, reason), owners, now).await;
        self.publish_facts(vec![swept]).await;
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
        self.store.forget_worktree_repository(repo).await;
        let mut facts = Vec::with_capacity(2 * rows.len() + 1);
        for (wt, owners) in rows {
            facts.push(Event::new(WORKTREE_DELETED, &wt.path));
            let wt = Worktree {
                main_repo: repo.into(),
                ..wt
            };
            let entry = log_entry(&wt, "forgotten", REPOSITORY_GONE_REASON);
            facts.push(self.swept(entry, owners, now).await);
        }
        let whole = Worktree {
            path: repo.into(),
            main_repo: repo.into(),
            ..Worktree::default()
        };
        let entry = log_entry(&whole, "forgotten", REPOSITORY_GONE_REASON);
        facts.push(self.swept(entry, repo_owners, now).await);
        self.publish_facts(facts).await;
    }
}

#[cfg(test)]
mod tests {
    use attn_rt::golang::rfc3339;
    use serde::Deserialize;

    use super::super::worktree_sweep_policy::kept_for_contents;
    use super::*;

    const PATH: &str = "/w/one";

    #[derive(Deserialize)]
    struct Values {
        swept: Vec<Swept>,
        kept: Vec<Kept>,
    }

    #[derive(Deserialize)]
    struct Swept {
        case: Case,
        cheap: Option<Answer>,
        looked: Answer,
    }

    #[derive(Debug, Clone, Default, Deserialize)]
    #[serde(default)]
    struct Case {
        created_at: String,
        last_activity_at: String,
        observed_at: String,
        pinned_at: String,
        refresh_error: String,
        branch: String,
        head_sha: String,
        merged_signal: String,
        detached: bool,
        prunable: bool,
        locked: bool,
        dirty_files: i64,
        stashes: i64,
        unpushed: i64,
        sessions: Vec<String>,
        seed_owned: bool,
        integration: String,
    }

    #[derive(Debug, Default, PartialEq, Deserialize)]
    #[serde(default)]
    struct Answer {
        status: String,
        reason: String,
        at: String,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Kept {
        status: String,
        sweep_at: String,
        last_use: String,
        save: bool,
        kept: bool,
    }

    impl From<SweepVerdict> for Answer {
        fn from(verdict: SweepVerdict) -> Answer {
            Answer {
                status: verdict.status.into(),
                reason: verdict.reason,
                at: verdict.at.map(rfc3339).unwrap_or_default(),
            }
        }
    }

    #[test]
    fn the_sweep_judges_as_go_does() {
        let values: Values =
            serde_json::from_str(include_str!("../../testdata/worktree_sweeps.json")).unwrap();
        let now = parse_rfc3339("2026-12-25T12:00:00Z").unwrap();
        let idle_for = Duration::from_secs(14 * 24 * 60 * 60);
        for Swept {
            case,
            cheap,
            looked,
        } in values.swept
        {
            let named = format!("{case:?}");
            let state = WorktreeState {
                path: PATH.into(),
                prunable: case.prunable,
                locked: case.locked,
                ..WorktreeState::default()
            };
            let facts = SweepContext {
                live_sessions: HashMap::from([(PATH.into(), case.sessions)]),
                seed_owned: case.seed_owned.then(|| PATH.into()).into_iter().collect(),
                integration: case.integration,
            };
            let wt = Worktree {
                path: PATH.into(),
                created_at: parse_rfc3339(&case.created_at),
                last_activity_at: case.last_activity_at,
                observed_at: case.observed_at,
                pinned_at: case.pinned_at,
                refresh_error: case.refresh_error,
                branch: case.branch,
                head_sha: case.head_sha,
                merged_signal: case.merged_signal,
                detached: case.detached,
                prunable: case.prunable,
                dirty: case.dirty_files > 0,
                dirty_files: case.dirty_files,
                stashes: case.stashes,
                unpushed: case.unpushed,
                ..Worktree::default()
            };
            let early = cheap_verdict(&wt, &state, &facts, now, idle_for);
            assert_eq!(early.map(Answer::from), cheap, "{named}");
            let after = verdict(&wt, &facts, now, idle_for);
            assert_eq!(Answer::from(after), looked, "{named}");
        }
        for case in values.kept {
            let row = Worktree {
                sweep_status: case.status.clone(),
                sweep_at: case.sweep_at.clone(),
                ..Worktree::default()
            };
            let last_use = parse_rfc3339(&case.last_use);
            let kept = kept_for_contents(&row, last_use, now, case.save);
            assert_eq!(kept.is_some(), case.kept, "{case:?}");
        }
    }
}
