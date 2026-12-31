use std::env::var;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_asks::automation::{ResolvedLocation, Snapshot};
use attn_foundation::command::HandlerError;
use attn_git::checkout_coordinator::{LeaseKind, canonical, checkout_mutation};
use attn_git::git_executor::{GitLane, GitTask};
use attn_git::worktree_maintenance::{CLEANUP_PREEMPTED, CleanupProtection};
use attn_git::{Error, disk};
use attn_machine::jobs::HandlerConfig;
use attn_rt::golang::parse_duration;
use attn_rt::{CancelCtx, CtxError, files};
use attn_store::AutomationRun;

use crate::automations::no_such_automation;
use crate::automations_schedule::interval_from_env;
use crate::prelude::*;
use crate::repos::AUTOMATION_GIT;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const KIND: &str = "automation_retention_sweep";

const KEEP: i64 = 200;

const MIN_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

const EVERY: Duration = Duration::from_secs(60 * 60);

pub fn register(f: &mut Features) {
    f.cron(
        KIND,
        Runs::AtHome,
        |_| {
            Some(interval_from_env(
                "ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL",
                EVERY,
            ))
        },
        HandlerConfig::default(),
        |d, _, _| async move {
            d.sweep_automation_runs(d.clock.now()).await;
            Ok("null".into())
        },
    );
}

fn runs_kept() -> i64 {
    let set = var("ATTN_AUTOMATION_RETENTION_KEEP").ok();
    let set = set.and_then(|set| set.trim().parse().ok());
    set.filter(|&keep| keep >= 0).unwrap_or(KEEP)
}

fn min_age() -> Duration {
    let set = var("ATTN_AUTOMATION_RETENTION_MIN_AGE").ok();
    set.and_then(|set| parse_duration(set.trim()))
        .unwrap_or(MIN_AGE)
}

/// Why the worktree of a run stays.
#[derive(Clone, Copy, PartialEq)]
pub enum Kept {
    LiveSession,
    BoundThread,
    Dirty,
}

#[derive(Default)]
pub struct Cleanup {
    pub cleaned: Vec<String>,
    pub kept_dirty: Vec<String>,
    pub kept_active: Vec<String>,
}

fn location_of(run: &AutomationRun) -> Result<ResolvedLocation, HandlerError> {
    let location = run.resolved_location_json.trim();
    if location.is_empty() {
        return Ok(ResolvedLocation::default());
    }
    let read = serde_json::from_str(location);
    Ok(read.map_err(|err| format!("automation run {} resolved location: {err}", run.id))?)
}

async fn is_there(path: &str) -> Result<bool, Error> {
    let looked = path.to_string();
    match files::outside(move |fs| disk::stat(fs, &looked)).await {
        Ok(_) => Ok(true),
        Err(err) if err.not_found() => Ok(false),
        Err(err) => Err(err),
    }
}

#[methods]
impl Daemon {
    async fn sweep_automation_runs(self: &Arc<Self>, now: SystemTime) {
        let logf = |line: String| self.logf(&format!("automation retention sweep: {line}"));
        let ids = match self
            .store
            .automation_definition_ids_including_deleted()
            .await
        {
            Ok(ids) => ids,
            Err(err) => return logf(format!("list definitions: {err}")),
        };
        if let Err(err) = self.remove_outputs_without_run().await {
            logf(format!("remove outputs without a run: {err}"));
        }
        let (keep, cutoff) = (runs_kept(), now - min_age());
        let expired = match self.store.expired_automation_definition_ids(cutoff).await {
            Ok(expired) => expired,
            Err(err) => return logf(format!("list removed definitions: {err}")),
        };
        let (mut pruned, mut dirty, mut bound) = (0, 0, 0);
        for id in ids {
            let runs = if expired.contains(&id) {
                if self.removed_routine_still_works(id).await {
                    continue;
                }
                if let Err(err) = self.close_removed_routine_chat(id).await {
                    logf(format!("close the routine chat of {id}: {err}"));
                    continue;
                }
                self.store.terminal_automation_runs(id).await
            } else {
                self.store.prunable_automation_runs(id, keep, cutoff).await
            };
            let runs = match runs {
                Ok(runs) => runs,
                Err(err) => {
                    logf(format!("list prunable runs for {id}: {err}"));
                    continue;
                }
            };
            for run in runs {
                match self.prune_automation_run(&run).await {
                    Ok(None) => pruned += 1,
                    Ok(Some(Kept::LiveSession)) => {}
                    Ok(Some(Kept::BoundThread)) => bound += 1,
                    Ok(Some(Kept::Dirty)) => {
                        dirty += 1;
                        logf(format!("keeping run {} (dirty worktree)", run.id));
                    }
                    Err(err) => logf(err.to_string()),
                }
            }
        }
        for id in expired {
            let deleted = self.store.delete_expired_automation_definition(id, cutoff);
            if let Err(err) = deleted.await {
                logf(format!("delete removed definition {id}: {err}"));
            }
        }
        if pruned > 0 || dirty > 0 || bound > 0 {
            logf(format!(
                "pruned {pruned} run(s), kept {dirty} dirty, {bound} bound to a live thread"
            ));
        }
    }

    async fn prune_automation_run(
        &self,
        run: &AutomationRun,
    ) -> Result<Option<Kept>, HandlerError> {
        let id = &run.id;
        let kept = self.keeps_automation_run(run).await;
        if let Some(kept) = kept.map_err(|err| format!("run {id}: {err}"))? {
            return Ok(Some(kept));
        }
        self.remove_automation_worktree(run)
            .await
            .map_err(|err| format!("remove worktree for run {id}: {err}"))?;
        let output = self.command_output_path(id).to_string_lossy().into_owned();
        for artifact in [self.automation_occurrence_path(id), output] {
            files::run(move |fs| disk::remove_file_if_any(fs, &artifact))
                .await
                .map_err(|err| format!("remove artifact for run {id}: {err}"))?;
        }
        self.store
            .delete_automation_run(id)
            .await
            .map_err(|err| format!("delete run {id}: {err}"))?;
        Ok(None)
    }

    async fn keeps_automation_run(
        &self,
        run: &AutomationRun,
    ) -> Result<Option<Kept>, HandlerError> {
        if let Some(kept) = self.uses_automation_run(run).await? {
            return Ok(Some(kept));
        }
        let worktree = &location_of(run)?.worktree;
        if worktree.is_empty() || !is_there(worktree).await? {
            return Ok(None);
        }
        let ctx = CancelCtx::background();
        let clean = self
            .repositories
            .git
            .run(&ctx, AUTOMATION_GIT, |ctx, client| async move {
                client.is_worktree_clean(&ctx, worktree).await
            });
        Ok((!clean.await?).then_some(Kept::Dirty))
    }

    /// Whether a session or a thread still needs the run.
    async fn uses_automation_run(&self, run: &AutomationRun) -> Result<Option<Kept>, HandlerError> {
        let session = &run.session_id;
        if session.is_empty() {
            return Ok(None);
        }
        let snapshot: Snapshot = serde_json::from_str(&run.snapshot_json)
            .map_err(|err| format!("automation run {} snapshot: {err}", run.id))?;
        if !snapshot.bot.is_empty() {
            return Ok(None);
        }
        if self
            .store
            .for_profile(&run.profile_id)
            .session(session.as_str())
            .await
            .is_some()
        {
            return Ok(Some(Kept::LiveSession));
        }
        let bound = self
            .store
            .automation_session_has_continuity_binding(session);
        Ok(bound.await?.then_some(Kept::BoundThread))
    }

    async fn remove_automation_worktree(&self, run: &AutomationRun) -> Result<(), HandlerError> {
        let location = location_of(run)?;
        if location.worktree.is_empty() {
            return Ok(());
        }
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance
            .try_automatic_removal(&CancelCtx::background())
            .await?;
        let ctx = protection.ctx();
        let path = canonical(&location.worktree).await;
        let mut key = self.checkout_key_for_path(&path).await;
        if key.main_repo.is_empty() {
            key.main_repo = location.main_repository.clone();
        }
        let checkouts = &self.repositories.checkouts;
        let mut lease = checkouts
            .acquire_exclusive(ctx, key.clone(), LeaseKind::Removing)
            .await?;
        let target = loop {
            if self.uses_automation_run(run).await?.is_some() {
                return Err(Error::ended(CtxError::Cause(CLEANUP_PREEMPTED.into())).into());
            }
            self.require_finished_checkout_claimed(&path).await?;
            if !is_there(&path).await? {
                return Ok(());
            }
            let mut next = key.clone();
            let known = match self.store.worktree(&path).await {
                Some(worktree) => Some(worktree),
                None => self.worktree_in_git(ctx, &path).await,
            };
            if let Some(worktree) = known {
                (next.main_repo, next.branch) = (worktree.main_repo, worktree.branch);
            }
            if !lease.expand(ctx, next.clone()).await? {
                break next;
            }
        };
        let task = GitTask {
            lane: GitLane::Interactive,
            ..AUTOMATION_GIT
        };
        let (git, main_repo, path) = (&self.repositories.git, &location.main_repository, &path);
        checkout_mutation(
            git,
            ctx,
            Some(&lease),
            &target,
            task,
            |ctx, client| async move { client.delete_worktree(&ctx, main_repo, path, false).await },
        )
        .await?;
        Ok(())
    }

    /// Removes the worktrees of an automation's runs that ended, except those that are in use or hold changes.
    pub(super) async fn clean_automation(
        &self,
        ctx: &CancelCtx,
        scope: &str,
        id: i64,
    ) -> Result<Cleanup, HandlerError> {
        if let Some(err) = ctx.err() {
            let why = format!("deadline exceeded waiting to run automation cleanup: {err}");
            return Err(why.into());
        }
        let store = self.store.for_profile(scope);
        let definition = store.automation_definition_including_deleted(id).await?;
        definition.ok_or_else(|| no_such_automation(id))?;
        let logf = |line: String| self.logf(&format!("automation cleanup {id}: {line}"));
        let mut done = Cleanup::default();
        for run in self.store.terminal_automation_runs(id).await? {
            let run_id = &run.id;
            let worktree = match location_of(&run) {
                Ok(location) => location.worktree,
                Err(err) => {
                    logf(format!("run {run_id}: {err}"));
                    continue;
                }
            };
            if worktree.is_empty() || !is_there(&worktree).await.unwrap_or(false) {
                continue;
            }
            match self.keeps_automation_run(&run).await {
                Err(err) => logf(format!("run {run_id}: {err}")),
                Ok(Some(Kept::Dirty)) => done.kept_dirty.push(run.id),
                Ok(Some(kept)) => {
                    let why = match kept == Kept::LiveSession {
                        true => "live session",
                        false => "bound continuity thread",
                    };
                    logf(format!("run {run_id}: kept active ({why})"));
                    done.kept_active.push(run.id);
                }
                Ok(None) => match self.remove_automation_worktree(&run).await {
                    Ok(()) => done.cleaned.push(run.id),
                    Err(err) => logf(format!("run {run_id}: {err}")),
                },
            }
        }
        let (cleaned, dirty, active) = (
            done.cleaned.len(),
            done.kept_dirty.len(),
            done.kept_active.len(),
        );
        if cleaned > 0 || dirty > 0 || active > 0 {
            logf(format!(
                "cleaned {cleaned} worktree(s), kept {dirty} dirty, {active} active"
            ));
        }
        Ok(done)
    }
}
