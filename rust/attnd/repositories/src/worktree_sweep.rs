use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::setting::{
    WORKTREE_CLEANUP_IDLE_DAYS, WORKTREE_SWEEP_DIRTY_ENABLED, WORKTREE_SWEEP_ENABLED, parse_bool,
};
use attn_git::worktree_maintenance::{CLEANUP_PREEMPTED, SweepLease};
use attn_git::{Error, Result, disk};
use attn_machine::jobs;
use attn_machine::jobs::{HandlerConfig, Job};
use attn_protocol::{WebSocketEvent, WorktreeSweepEntry};
use attn_rt::bus::Event;
use attn_rt::golang::{parse_duration, rfc3339_local};
use attn_rt::{CancelCtx, CtxError, files};
use attn_store::worktree_verdict::{CONTENTS_RECHECK, SweepVerdict};
use attn_store::*;
use serde::{Deserialize, Serialize};

use crate::prelude::*;
use crate::worktree_registry::{WORKTREE_DELETED, worktree_state_changed};
use attnd_base::repositories::worktree::DeleteOptions;
use attnd_base::repositories::worktree_saved::{Removal, RemovalFailure};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

pub const SWEEP_KIND: &str = "worktree_sweep";

pub const WORKTREE_SWEPT: &str = "worktree.swept";

const REPOSITORY_GONE_REASON: &str = "its repository folder is gone; attn tracks the repository again when you create a worktree there";

pub const SWEEP_OFF_REASON: &str =
    "eligible now; the sweep is off (Settings › Files and locations › Worktree cleanup)";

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
        let days = (days(&forced).or_else(set))
            .or_else(|| days(WORKTREE_CLEANUP_IDLE_DAYS.default))
            .expect("the default idle window is a number of days");
        Duration::from_secs(days * DAY_SECONDS)
    }

    pub fn worktree_sweep_enabled(&self) -> bool {
        parse_bool(&self.setting(&WORKTREE_SWEEP_ENABLED))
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

    async fn sweep_pass(
        self: &Arc<Self>,
        lease: &SweepLease,
        now: SystemTime,
        counts: &mut SweepCounts,
    ) -> Result<()> {
        let ctx = lease.ctx();
        let repos = self.store.monitored_worktree_repositories().await;
        for repo in &repos {
            ended(ctx)?;
            let looked = repo.clone();
            let looked = files::outside(move |fs| disk::stat(fs, looked)).await;
            if looked.is_err_and(|err| err.not_found()) {
                self.forget_missing_repository(repo, now).await;
                continue;
            }
            match self.reconcile_worktree_registry(ctx, repo, now).await {
                Ok(_) => counts.refreshed += 1,
                Err(_) => ended(ctx)?,
            }
        }
        self.sweep_by_policy(lease, now, counts).await?;
        if counts.removed > 0 {
            self.logf(&format!(
                "worktree sweep: reclaimed {} worktree(s), kept {}",
                counts.removed, counts.kept
            ));
        }
        Ok(())
    }

    /// Records how a removal ended. Only a sweep that was cut short is an error.
    pub(super) async fn settle_swept(
        &self,
        removed: Removal<()>,
        wt: &Worktree,
        removal: &DeleteOptions,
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
                    at: Some(now + CONTENTS_RECHECK),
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

    /// Records why a worktree stays, when that changed.
    pub async fn record_sweep_verdict(&self, wt: &Worktree, verdict: SweepVerdict) {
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
