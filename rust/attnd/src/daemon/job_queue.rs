//! The queue of background jobs, which runs another set of kinds on a home than on an outpost.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::buildinfo;
use attn_machine::jobs::{CRON_KEY, EnqueueOptions, HandlerConfig, Job, Options, Runner, State};
use attn_store::JobStore;
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};

use super::facts::TASK_CHANGED;
use super::features::Runs;
use super::{Daemon, Features, Step};
use crate::home::JobOwners;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Stopped,
    Outpost,
    Home,
}

type Settled = Option<oneshot::Sender<()>>;

pub struct JobQueue {
    runner: Mutex<Option<Runner>>,
    changed: mpsc::Sender<Settled>,
    changes: Mutex<Option<mpsc::Receiver<Settled>>>,
}

impl Default for JobQueue {
    fn default() -> JobQueue {
        let (changed, changes) = mpsc::channel(1);
        JobQueue {
            runner: Mutex::default(),
            changed,
            changes: Mutex::new(Some(changes)),
        }
    }
}

impl JobQueue {
    /// None before the start and while the home is held since the start.
    pub fn runner(&self) -> Option<Runner> {
        self.runner.lock().clone()
    }

    /// Asks the queue to run as the daemon's role now says.
    pub fn refresh_role(&self) {
        let _ = self.changed.try_send(None);
    }

    /// As `refresh_role`, and waits until it does.
    pub async fn settle_role(&self) {
        let (settled, wait) = oneshot::channel();
        if self.changed.send(Some(settled)).await.is_ok() {
            let _ = wait.await;
        }
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::StartJobQueue, |d, _| async move {
        d.run_job_queue().await
    });
    f.step(Step::RefreshJobQueueRole, |d, _| async move {
        d.jobs.refresh_role();
        Ok(())
    });
    f.step(Step::SettleJobQueueRole, |d, ctx| async move {
        let maintenance = &d.repositories.maintenance;
        let _sweep_preempted = maintenance.protect_from_automatic_cleanup(&ctx).await;
        d.jobs.settle_role().await;
        Ok(())
    });
}

/// Whose jobs those are that ended or went away, as they were last seen.
type KnownOwners = Arc<Mutex<HashMap<String, JobOwners>>>;

impl Daemon {
    fn job_queue_role(&self) -> Role {
        if self.role.idle_reason().is_some() {
            Role::Stopped
        } else if self.role.active() {
            Role::Home
        } else {
            Role::Outpost
        }
    }

    async fn run_job_queue(self: &Arc<Self>) -> Result<(), String> {
        let Some(mut changes) = self.jobs.changes.lock().take() else {
            return Ok(());
        };
        let mut role = self.job_queue_role();
        self.start_job_queue(role).await?;
        let d = self.clone();
        self.life.go("jobQueue", async move {
            loop {
                let change = tokio::select! {
                    biased;
                    () = d.life.done().cancelled() => return d.stop_job_queue().await,
                    change = changes.recv() => change.flatten(),
                };
                let current = d.job_queue_role();
                if current != role {
                    d.stop_job_queue().await;
                    if let Err(err) = d.start_job_queue(current).await {
                        d.logf(&format!("background jobs after enrollment change: {err}"));
                    }
                    role = current;
                }
                if let Some(settled) = change {
                    let _ = settled.send(());
                }
            }
        });
        Ok(())
    }

    async fn stop_job_queue(&self) {
        if let Some(runner) = self.jobs.runner() {
            runner.stop().await;
        }
    }

    async fn start_job_queue(self: &Arc<Self>, role: Role) -> Result<(), String> {
        if role == Role::Stopped {
            return Ok(());
        }
        if role == Role::Home {
            self.import_legacy_tasks().await;
        }
        let logging = Arc::downgrade(self);
        let log = Arc::new(move |line: String| {
            if let Some(d) = logging.upgrade() {
                d.logf(&line);
            }
        });
        let kinds = self.features.jobs.iter().filter_map(|job| {
            let here = job.runs == Runs::Everywhere || role == Role::Home;
            let every = match job.every {
                Some(every) => Some(every(self)?),
                None => None,
            };
            here.then_some((job, every))
        });
        let kinds: Vec<_> = kinds.collect();
        let root = self.data_root.to_string_lossy();
        let mut store = JobStore::new(self.store.clone(), &root, log.clone());
        let harness_crons = self.sessions.registered().crons.lock().clone();
        let names = kinds.iter().map(|(job, _)| job.kind.to_string());
        let names: Vec<String> = names
            .chain(harness_crons.iter().map(|cron| cron.kind.clone()))
            .collect();
        if role != Role::Home {
            store.only_kinds(&names);
        }
        let runner = Runner::new(Options {
            store: Some(Arc::new(store)),
            data_dir: root.into_owned(),
            build: buildinfo::get().source_fingerprint.clone(),
            log,
            clock: self.clock.clone(),
        });
        for (job, every) in kinds {
            let handler = job.handler(Arc::downgrade(self));
            let registered = match every {
                Some(every) => runner.register_cron(job.kind, every, handler, job.config),
                None => runner.register_with(job.kind, handler, job.config),
            };
            if let Err(err) = registered {
                self.logf(&format!("background jobs: register {}: {err}", job.kind));
            }
        }
        for cron in &harness_crons {
            let registered = runner.register_cron(
                &cron.kind,
                cron.interval,
                cron.handler(),
                HandlerConfig::default(),
            );
            if let Err(err) = registered {
                self.logf(&format!("background jobs: register {}: {err}", cron.kind));
            }
        }
        self.follow_jobs(&runner).await;
        runner
            .start()
            .await
            .map_err(|err| format!("start background jobs: {err}"))?;
        *self.jobs.runner.lock() = Some(runner.clone());
        for cron in harness_crons.iter().filter(|cron| cron.run_on_start) {
            let now = EnqueueOptions {
                unique_key: CRON_KEY.into(),
                run_now: true,
                ..EnqueueOptions::default()
            };
            if let Err(err) = runner.enqueue(&cron.kind, now).await {
                self.logf(&format!(
                    "background jobs: queue {} at start: {err}",
                    cron.kind
                ));
            }
        }
        if role == Role::Home {
            self.keep_conversations_at_start(&runner).await;
            self.settle_harvest_conditions().await;
            self.settle_seed_waits().await;
        }
        Ok(())
    }

    async fn follow_jobs(self: &Arc<Self>, runner: &Runner) {
        let known = KnownOwners::default();
        if let Ok(existing) = runner.list().await {
            for job in existing.iter().filter(|job| job.state != State::Done) {
                let owners = self.job_owners(job).await;
                if owners.profile_owned {
                    known.lock().insert(job.id.clone(), owners);
                }
            }
        }
        let (d, jobs, owners) = (Arc::downgrade(self), runner.clone(), known);
        runner.on_change(Arc::new(move |id| {
            let (d, jobs, known) = (d.upgrade(), jobs.clone(), owners.clone());
            Box::pin(async move {
                let Some(d) = d else { return };
                let job = jobs.get(&id).await.ok().flatten();
                let owners = d.owners_of_changed(&known, &id, job.as_ref()).await;
                match owners.profiles.is_empty() && !owners.profile_owned {
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "the job queue writes in its own database"
                    )]
                    true => d.publish_fact(TASK_CHANGED, &id).await,
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "the job queue writes in its own database"
                    )]
                    false => d.publish_fact_with(TASK_CHANGED, &id, &owners).await,
                }
            })
        }));
        let d = Arc::downgrade(self);
        runner.on_terminal_failure(Arc::new(move |job| {
            let d = d.upgrade();
            Box::pin(async move {
                if let Some(d) = d {
                    d.notify_task_terminal_failure(&job).await;
                }
            })
        }));
        let d = Arc::downgrade(self);
        runner.on_success(Arc::new(move |job| {
            let d = d.upgrade();
            Box::pin(async move {
                if let Some(d) = d {
                    d.resolve_task_failure(&job).await;
                }
            })
        }));
    }

    async fn owners_of_changed(
        &self,
        known: &KnownOwners,
        id: &str,
        job: Option<&Job>,
    ) -> JobOwners {
        let Some(job) = job else {
            return known.lock().remove(id).unwrap_or_default();
        };
        let mut owners = self.job_owners(job).await;
        let mut known = known.lock();
        let before = known.get(id).cloned().unwrap_or_default();
        if job.state == State::Done {
            known.remove(id);
            owners.profile_owned |= before.profile_owned;
        } else if !owners.profile_owned {
            return owners;
        }
        if owners.profiles.is_empty() {
            owners.profiles = before.profiles;
        }
        if job.state != State::Done {
            known.insert(id.into(), owners.clone());
        }
        owners
    }
}
