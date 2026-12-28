use std::sync::Arc;
use std::time::SystemTime;

use attn_machine::jobs::{self, Change, DirLock, Job, NewJob, State, Which};
use attn_rt::{BoxFuture, files};
use parking_lot::Mutex;
use rusqlite::Connection;

use crate::error::Result;
use crate::jobs::{JobRecord, change_job};
use crate::store::Store;

type Log = Arc<dyn Fn(String) + Send + Sync>;

/// The job queue's store: the store's job rows, and a lock on a folder for the one runner.
pub struct JobStore {
    kinds: Option<Vec<String>>,
    store: Store,
    lock_dir: String,
    log: Log,
    lock: Arc<Mutex<Option<DirLock>>>,
}

impl JobStore {
    pub fn new(store: Store, lock_dir: &str, log: Log) -> JobStore {
        JobStore {
            kinds: None,
            store,
            lock_dir: lock_dir.to_string(),
            log,
            lock: Arc::default(),
        }
    }

    /// Jobs of another kind stay queued.
    pub fn only_kinds(&mut self, kinds: &[String]) {
        self.kinds = Some(kinds.to_vec());
    }

    fn call<T: Send + 'static, F>(
        &self,
        work: impl FnOnce(Store) -> F + Send + 'static,
    ) -> BoxFuture<std::result::Result<T, String>>
    where
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let store = self.store.clone();
        Box::pin(async move { work(store).await.map_err(|err| err.to_string()) })
    }
}

fn record_to_job(rec: JobRecord) -> Job {
    let json = |text: String| match text.trim().is_empty() {
        true => String::new(),
        false => text,
    };
    Job {
        id: rec.id,
        kind: rec.kind,
        unique_key: rec.unique_key,
        priority: rec.priority,
        payload: json(rec.payload),
        result: json(rec.result),
        state: State::parse(&rec.state).unwrap_or(State::Dead),
        attempts: rec.attempts,
        max_attempts: rec.max_attempts,
        scheduled_at: rec.scheduled_at,
        last_error: rec.last_error,
        last_diagnostic: rec.last_diagnostic,
        requeued: rec.requeued,
        created_at: rec.created_at,
        updated_at: rec.updated_at,
        commit_guard: Arc::default(),
    }
}

fn job_to_record(job: &Job) -> JobRecord {
    JobRecord {
        id: job.id.clone(),
        kind: job.kind.clone(),
        unique_key: job.unique_key.clone(),
        priority: job.priority,
        payload: job.payload.clone(),
        result: job.result.clone(),
        state: job.state.as_str().to_string(),
        attempts: job.attempts,
        max_attempts: job.max_attempts,
        scheduled_at: job.scheduled_at,
        last_error: job.last_error.clone(),
        last_diagnostic: job.last_diagnostic.clone(),
        requeued: job.requeued,
        created_at: job.created_at,
        updated_at: job.updated_at,
    }
}

fn records_to_jobs(recs: Vec<JobRecord>) -> Vec<Job> {
    recs.into_iter().map(record_to_job).collect()
}

/// Asks for a job in the transaction of a change of home.db that needs it. Whoever made the change wakes the queue.
pub(crate) fn enqueue_in(tx: &Connection, asked: NewJob, now: SystemTime) -> Result<()> {
    change_job(tx, &asked.entry(), |existing| {
        let job = asked.over(existing.map(record_to_job), now);
        Ok(Some(job_to_record(&job)))
    })?;
    Ok(())
}

impl Store {
    /// Saves a job by itself. Whoever saves it wakes the queue.
    pub async fn save_job(&self, asked: NewJob) -> Result<()> {
        let now = self.0.clock.now();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                enqueue_in(&tx, asked, now)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }
}

impl jobs::Store for JobStore {
    /// Brings the jobs that waited while no queue could run.
    fn init(&self) -> BoxFuture<std::result::Result<(), String>> {
        self.call(|store| async move { store.carry_following().await.map(drop) })
    }

    fn acquire_lock(&self) -> BoxFuture<std::result::Result<String, String>> {
        let (dir, log, held) = (self.lock_dir.clone(), self.log.clone(), self.lock.clone());
        Box::pin(async move {
            let lock = files::run(move |fs| DirLock::acquire(fs, &dir, log)).await?;
            let path = lock.path().to_string();
            *held.lock() = Some(lock);
            Ok(path)
        })
    }

    fn release_lock(&self, token: String) -> BoxFuture<()> {
        let held = self.lock.clone();
        Box::pin(async move {
            let mut held = held.lock();
            if held.as_ref().is_some_and(|lock| lock.path() == token) {
                *held = None;
            }
        })
    }

    fn load(&self, id: &str) -> BoxFuture<std::result::Result<Option<Job>, String>> {
        let which = Which::id(id);
        self.call(move |store| async move { Ok(store.job(which).await?.map(record_to_job)) })
    }

    fn load_by_key(
        &self,
        kind: &str,
        unique_key: &str,
    ) -> BoxFuture<std::result::Result<Option<Job>, String>> {
        let which = Which::key(kind, unique_key);
        self.call(move |store| async move { Ok(store.job(which).await?.map(record_to_job)) })
    }

    fn change(
        &self,
        which: Which,
        change: Change,
    ) -> BoxFuture<std::result::Result<Option<Job>, String>> {
        self.call(move |store| async move {
            let change = |found: Option<JobRecord>| {
                let changed = change(found.map(record_to_job))?;
                Ok(changed.as_ref().map(job_to_record))
            };
            Ok(store.change_job(which, change).await?.map(record_to_job))
        })
    }

    fn change_running(
        &self,
        mut change: Box<dyn FnMut(Job) -> Job + Send>,
    ) -> BoxFuture<std::result::Result<usize, String>> {
        self.call(move |store| async move {
            let change = move |job| job_to_record(&change(record_to_job(job)));
            store.change_running_jobs(change).await
        })
    }

    fn delete(&self, id: &str) -> BoxFuture<std::result::Result<(), String>> {
        let id = id.to_string();
        self.call(move |store| async move { store.delete_job(&id).await })
    }

    fn list(&self) -> BoxFuture<std::result::Result<Vec<Job>, String>> {
        self.call(|store| async move { store.jobs().await.map(records_to_jobs) })
    }

    fn eligible(
        &self,
        now: SystemTime,
        limit: usize,
    ) -> BoxFuture<std::result::Result<Vec<Job>, String>> {
        let kinds = self.kinds.clone();
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.call(move |store| async move {
            let found = store.eligible_jobs(now, limit, kinds.as_deref()).await;
            found.map(records_to_jobs)
        })
    }

    fn next_scheduled(&self) -> BoxFuture<std::result::Result<Option<SystemTime>, String>> {
        let kinds = self.kinds.clone();
        self.call(move |store| async move { store.next_scheduled_job(kinds.as_deref()).await })
    }

    fn trim_done(&self, cutoff: SystemTime) -> BoxFuture<std::result::Result<usize, String>> {
        self.call(move |store| async move { store.trim_done_jobs(cutoff).await })
    }
}
