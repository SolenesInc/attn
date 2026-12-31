//! What follows once the folder of a worktree is gone: its sessions close, and its seeds get a note.

use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_foundation::who::Actor;
use attn_git::checkout_coordinator::CheckoutLease;
use attn_git::{Error, Result};
use attn_machine::jobs::{Failure, Followed, HandlerConfig, State, encode};
use attn_protocol::WorktreeRemovedMessage;
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_store::{SavedCheckout, WaitingJob, Worktree, WorktreeRemoval};
use serde_json::Value;

use crate::prelude::*;
use crate::worktree_registry::WORKTREE_DELETED;
use attnd_base::machines::awaited::bridge_answered;
use attnd_base::pausepoints::WORKTREE_SESSIONS_CLOSED;
use attnd_base::repositories::error_of;
use attnd_base::repositories::worktree::DeleteOptions;
use attnd_base::repositories::worktree_removed::{KIND, RemovedWorktree};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        max_concurrent: usize::MAX,
        ..HandlerConfig::default()
    };
    f.job(KIND, Runs::Everywhere, config, |d, ctx, job| async move {
        let removed: RemovedWorktree = job.decode_payload()?;
        d.follow_removed_worktree(&ctx, removed).await?;
        Ok(String::new())
    });
}

/// The job that follows a removal. Only whoever answers for the closed sessions waits for it.
#[must_use]
pub struct Following {
    path: String,
    job: Followed,
}

impl Following {
    pub async fn done(self) -> Result<()> {
        let why = match self.job.ended().await {
            Some(job) if job.state == State::Done => return Ok(()),
            Some(job) => job.last_error,
            None => "the background jobs are stopped, and it is done when they run again".into(),
        };
        let path = self.path;
        Err(Error::new(format!(
            "worktree {path} was removed, but closing its sessions and noting its seeds failed: {why}"
        )))
    }
}

#[methods]
impl Daemon {
    /// Saves that the worktree is gone together with the job that follows. `saved` is the save that holds its files, and
    /// `seeds` is None when nobody could say which seeds were worked on in it.
    pub async fn finalize_deleted_worktree(
        self: &Arc<Self>,
        wt: &Worktree,
        saved: Option<&SavedCheckout>,
        seeds: Option<Vec<String>>,
        opts: &DeleteOptions,
        lease: CheckoutLease,
    ) -> Result<Following> {
        self.forget_checkouts_removed_with(wt, &lease).await;
        let path = &wt.path;
        let removed = RemovedWorktree {
            machine: self.store.machine_id().into(),
            main_repo: wt.main_repo.clone(),
            path: path.clone(),
            branch: wt.branch.clone(),
            profiles: self.worktree_owner_profiles(path, &opts.requester).await,
            seeds,
            note: opts.note(wt),
            by: opts.by.clone(),
        };
        let unsaved = |err: String| {
            Error::new(format!(
                "worktree {path} was removed, but recording that failed: {err}"
            ))
        };
        let payload = encode(&removed).map_err(|err| unsaved(err.to_string()))?;
        let job = WaitingJob::new(KIND, payload);
        let runner = self.jobs.runner();
        let followed = runner.as_ref().map(|runner| runner.follow(&job.id));
        let removal = WorktreeRemoval {
            path: path.clone(),
            generation: saved.map(|row| row.generation.clone()),
            facts: vec![Event::new(WORKTREE_DELETED, path)],
            job,
        };
        let recorded = self
            .store
            .finish_worktree_removal(removal, self.clock.wall());
        let recorded = recorded.await.map_err(|err| unsaved(err.to_string()))?;
        if let Some(row) = saved {
            for older in recorded.superseded {
                self.logf(&format!(
                    "worktree {path}: a newer save of branch {} supersedes {older}, which stays in the repository",
                    row.branch
                ));
            }
            self.repositories
                .checkouts
                .leftover_settled(&row.generation);
        }
        self.announce_committed().await;
        if let Some(runner) = &runner {
            runner.wake();
        }
        self.queue_native_build_cache_prune().await;
        drop(lease);
        Ok(Following {
            path: path.clone(),
            job: followed
                .filter(|_| recorded.queued)
                .unwrap_or_else(Followed::nothing),
        })
    }

    /// Safe to run twice: then its seeds can get the note twice.
    async fn follow_removed_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        removed: RemovedWorktree,
    ) -> std::result::Result<(), Failure> {
        let RemovedWorktree {
            machine,
            main_repo,
            path,
            branch,
            seeds,
            note,
            by,
            ..
        } = removed;
        let at_home = self.enrollment_status().is_home();
        let made_again = self.is_here(&machine) && self.store.worktree(&path).await.is_some();
        if made_again && (!at_home || seeds.is_none()) {
            self.logf(&format!(
                "worktree {path}: it was made again before its removal was followed, so its sessions stay and its seeds get no note"
            ));
            return Ok(());
        }
        let seeds = match seeds {
            Some(seeds) => seeds,
            None if at_home => {
                let plan = self.prepare_worktree_removal_here(&machine, &main_repo, &path, &branch);
                plan.await.map_err(|err| err.to_string())?.seeds
            }
            None => {
                let wt = Worktree {
                    main_repo,
                    path: path.clone(),
                    branch,
                    ..Worktree::default()
                };
                let plan = self.plan_worktree_removal(ctx, &wt).await;
                plan.map_err(unless_away)?.seeds
            }
        };
        if !at_home {
            let told = self.tell_worktree_removed(ctx, &path, Some(seeds), Some(note), &by);
            return told.await.map_err(unless_away);
        }
        if !made_again {
            self.close_worktree_sessions(&machine, &path, actor_of(&by))
                .await;
        }
        crashpoint::at(WORKTREE_SESSIONS_CLOSED).await;
        self.note_worktree_seeds(&path, &seeds, &note).await;
        Ok(())
    }

    pub async fn tell_worktree_removed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        path: &str,
        seeds: Option<Vec<String>>,
        note: Option<String>,
        by: &str,
    ) -> Result<()> {
        let removed = WorktreeRemovedMessage {
            by: Some(attn_protocol::ActorRef::new(by)),
            path: path.into(),
            seeds,
            note,
            ..WorktreeRemovedMessage::new()
        };
        let told: std::result::Result<Value, _> = self.call(ctx, removed).await;
        told.map(|_| ()).map_err(error_of)
    }

    /// The home's part after a worktree of the machine `target` went: the sessions in it close, and its seeds get a note.
    pub async fn worktree_removed_here(
        self: &Arc<Self>,
        target: &str,
        path: &str,
        seeds: &[String],
        note: &str,
        by: Actor,
    ) {
        self.close_worktree_sessions(target, path, by).await;
        self.note_worktree_seeds(path, seeds, note).await;
    }

    async fn note_worktree_seeds(&self, path: &str, seeds: &[String], note: &str) {
        for seed in seeds {
            if let Err(err) = self.note_removed_worktree(seed, note).await {
                self.logf(&format!(
                    "worktree removal: noting {path} on seed {seed}: {err}"
                ));
            }
        }
    }
}

pub fn actor_of(by: &str) -> Actor {
    Actor::parse(by).unwrap_or(Actor::ATTN)
}

/// A home that answered refused. One that did not is away, and is asked again.
fn unless_away(err: Error) -> Failure {
    match bridge_answered(&err) {
        true => err.to_string().into(),
        false => Failure::not_now(err.to_string()),
    }
}
