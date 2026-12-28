use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::clock::FuncTimer;
use attn_rt::{
    BoxFuture, CancelCtx, Clock, CtxError, Hold, Lifetime, files, golang, panics, random,
};
use tokio::sync::Notify;

use super::cron::{CRON_KEY, PendingArm, not_armed};
use super::cron_panics::CronPanics;
use super::{CommitGuard, Error, Failure, Job, State, Store};

pub const MAX_ATTEMPTS: i64 = 5;
pub const BACKOFF_BASE: Duration = Duration::from_mins(1);
pub const BACKOFF_CAP: Duration = Duration::from_hours(1);
pub const HANDLER_TIMEOUT: Duration = Duration::from_mins(5);
pub const RETENTION: Duration = Duration::from_hours(30 * 24);
pub const TRIM_INTERVAL: Duration = Duration::from_hours(1);
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const POLL_TIMER: &str = "jobs-poll";
const TRIM_TIMER: &str = "jobs-trim";

const ELIGIBLE_PAGE: usize = 1000;

type Log = Arc<dyn Fn(String) + Send + Sync>;

/// Does one job. Its result is JSON, or empty. When its context ends it stops soon, and the runner waits for it.
pub type Handler = Arc<dyn Fn(CancelCtx, Job) -> BoxFuture<Result<String, Failure>> + Send + Sync>;

pub type OnChange = Arc<dyn Fn(String) -> BoxFuture<()> + Send + Sync>;
pub type OnEnd = Arc<dyn Fn(Job) -> BoxFuture<()> + Send + Sync>;

#[derive(Clone)]
pub(super) struct Entry {
    run: Handler,
    timeout: Duration,
    limit: usize,
    /// Of a cron kind.
    pub interval: Option<Duration>,
}

/// Zeros take the runner's own values.
#[derive(Clone, Copy, Debug, Default)]
pub struct HandlerConfig {
    pub timeout: Duration,
    /// How many jobs of the kind run at once: one, unless it is set.
    pub max_concurrent: usize,
}

#[derive(Clone, Debug, Default)]
pub struct EnqueueOptions {
    /// Names the one entry that a second call changes instead of adding another.
    pub unique_key: String,
    /// JSON. An entry keeps its payload when it is empty.
    pub payload: String,
    pub delay: Duration,
    pub run_now: bool,
    pub priority: i64,
    pub max_attempts: i64,
}

pub struct Options {
    pub store: Option<Arc<dyn Store>>,
    /// The folder where a panic wrote down the job that it stopped.
    pub data_dir: String,
    /// Names this build of the daemon.
    pub build: String,
    pub log: Log,
    pub clock: Clock,
}

#[derive(Default)]
struct Callbacks {
    on_change: Option<OnChange>,
    on_terminal_failure: Option<OnEnd>,
    on_success: Option<OnEnd>,
}

#[derive(Default)]
pub(super) struct Registry {
    callbacks: Callbacks,
    pub handlers: BTreeMap<String, Entry>,
    pub pending_arms: BTreeMap<String, PendingArm>,
    pub cron_panics: BTreeMap<String, CronPanics>,
    pub start_error: Option<String>,
    runs: HashMap<String, Arc<ActiveRun>>,
    inflight: HashMap<String, usize>,
}

struct ActiveRun {
    ctx: CancelCtx,
    guard: Arc<CommitGuard>,
    /// Ends once the job's outcome is saved.
    over: CancelCtx,
}

/// What wakes the loop. The step clock counts as busy from a wake until the loop has done what it asked for.
#[derive(Default)]
struct Signals {
    work: bool,
    tick: bool,
    busy: Option<Hold>,
    stopped: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Signal {
    Work,
    Tick,
}

#[derive(Default)]
struct Turn {
    token: Option<String>,
    stopped: bool,
}

/// Runs the jobs of one store from its start to its stop. It starts once. Without a store it refuses or does nothing.
#[derive(Clone)]
pub struct Runner(Option<Queue>);

/// A clone for a task that goes on by itself.
#[derive(Clone)]
pub(super) struct Queue(Arc<Inner>);

impl Deref for Queue {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

pub(super) struct Inner {
    pub store: Arc<dyn Store>,
    pub data_dir: String,
    pub build: String,
    pub log: Log,
    clock: Clock,
    life: Lifetime,
    pub state: parking_lot::Mutex<Registry>,
    /// Makes a read and the save that rests on it one step, and lets a job's queued state be told before it runs.
    io: tokio::sync::Mutex<()>,
    signals: parking_lot::Mutex<Signals>,
    woken: Notify,
    /// Ends when the runner stops, and then no job starts.
    done: CancelCtx,
    loop_over: CancelCtx,
    turn: tokio::sync::Mutex<Turn>,
}

impl Runner {
    /// Call it on a runtime thread.
    pub fn new(options: Options) -> Runner {
        let queue = options.store.map(|store| {
            Queue(Arc::new(Inner {
                store,
                data_dir: options.data_dir,
                build: options.build,
                log: options.log,
                clock: options.clock,
                life: Lifetime::new(),
                state: parking_lot::Mutex::default(),
                io: tokio::sync::Mutex::default(),
                signals: parking_lot::Mutex::default(),
                woken: Notify::new(),
                done: CancelCtx::background(),
                loop_over: CancelCtx::background(),
                turn: tokio::sync::Mutex::default(),
            }))
        });
        Runner(queue)
    }

    pub fn disabled(&self) -> bool {
        self.0.is_none()
    }

    pub(super) fn queue(&self) -> Result<&Queue, Error> {
        self.0.as_ref().ok_or(Error::Disabled)
    }

    /// Runs to its end even when the caller stops waiting for it.
    async fn whole<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        work: impl FnOnce(Queue) -> F,
    ) -> Result<T, Error> {
        let queue = self.queue()?.clone();
        let life = queue.life.clone();
        Ok(crate::whole(&life, "jobs-call", work(queue)).await)
    }

    /// Called with the id of a job that changed, one call after the other for one change.
    pub fn on_change(&self, call: OnChange) {
        if let Some(queue) = &self.0 {
            queue.state.lock().callbacks.on_change = Some(call);
        }
    }

    /// Called with a job that will not be tried again.
    pub fn on_terminal_failure(&self, call: OnEnd) {
        if let Some(queue) = &self.0 {
            queue.state.lock().callbacks.on_terminal_failure = Some(call);
        }
    }

    pub fn on_success(&self, call: OnEnd) {
        if let Some(queue) = &self.0 {
            queue.state.lock().callbacks.on_success = Some(call);
        }
    }

    pub fn register(&self, kind: &str, handler: Handler) -> Result<(), Error> {
        self.register_with(kind, handler, HandlerConfig::default())
    }

    pub fn register_with(
        &self,
        kind: &str,
        handler: Handler,
        config: HandlerConfig,
    ) -> Result<(), Error> {
        self.queue()?.register(kind, handler, config, None)
    }

    pub fn registered_kinds(&self) -> Vec<String> {
        let queue = self.0.as_ref();
        queue.map_or(Vec::new(), |queue| {
            queue.state.lock().handlers.keys().cloned().collect()
        })
    }

    pub async fn start(&self) -> Result<(), String> {
        let started = self.whole(|queue| async move { queue.start().await });
        started.await.unwrap_or(Ok(()))
    }

    /// Starts no more jobs and waits for those that run.
    pub async fn stop(&self) {
        if let Some(queue) = &self.0 {
            queue.stop().await;
        }
    }

    /// Adds a job, or changes the entry that the unique key names. One that runs then runs once more.
    pub async fn enqueue(&self, kind: &str, options: EnqueueOptions) -> Result<Job, Error> {
        let kind = kind.to_string();
        self.whole(|queue| async move { queue.enqueue(&kind, options).await })
            .await?
    }

    /// Queues a job that failed for good or waits for its next try. None when there is no such job.
    pub async fn retry(&self, id: &str) -> Result<Option<Job>, Error> {
        let id = id.to_string();
        let retried = self.whole(|queue| async move { queue.retry(&id).await });
        Ok(retried.await??)
    }

    /// Ends the job's context unless it is writing its result down, and waits until it is over.
    pub async fn cancel(&self, id: &str) {
        if let Some(queue) = &self.0 {
            queue.cancel(id).await;
        }
    }

    pub async fn remove(&self, id: &str) {
        let id = id.to_string();
        let removed = self.whole(|queue| async move { queue.remove(&id).await });
        let _ = removed.await;
    }

    pub async fn remove_by_key(&self, kind: &str, unique_key: &str) {
        if unique_key.is_empty() {
            return;
        }
        let (kind, unique_key) = (kind.to_string(), unique_key.to_string());
        let removed = self.whole(|queue| async move {
            let existing = {
                let _io = queue.io.lock().await;
                queue.store.load_by_key(&kind, &unique_key).await
            };
            match existing {
                Ok(Some(existing)) => queue.remove(&existing.id).await,
                Ok(None) => {}
                Err(err) => (queue.log)(format!("jobs: remove {kind}/{unique_key}: {err}")),
            }
        });
        let _ = removed.await;
    }

    /// Every job but the entries of cron kinds, the last changed first.
    pub async fn list(&self) -> Result<Vec<Job>, String> {
        let Some(queue) = &self.0 else {
            return Ok(Vec::new());
        };
        let mut all = queue.store.list().await?;
        all.retain(|job| queue.cron_interval(&job.kind).is_none());
        all.sort_by_key(|job| std::cmp::Reverse(job.updated_at));
        Ok(all)
    }

    pub async fn get(&self, id: &str) -> Result<Option<Job>, String> {
        match &self.0 {
            Some(queue) => queue.store.load(id).await,
            None => Ok(None),
        }
    }

    pub async fn get_by_key(&self, kind: &str, unique_key: &str) -> Result<Option<Job>, String> {
        match &self.0 {
            Some(queue) if !unique_key.is_empty() => {
                queue.store.load_by_key(kind, unique_key).await
            }
            _ => Ok(None),
        }
    }

    /// Changes the payload of an entry in one step. The update gets the payload and returns the new one, or None to leave it.
    pub async fn update_payload(
        &self,
        kind: &str,
        unique_key: &str,
        update: impl FnOnce(&str) -> Result<Option<String>, String> + Send + 'static,
    ) -> Result<(), Error> {
        let (kind, unique_key) = (kind.to_string(), unique_key.to_string());
        let updated = self.whole(|queue| async move {
            let id = {
                let _io = queue.io.lock().await;
                let Some(mut job) = queue.store.load_by_key(&kind, &unique_key).await? else {
                    return Ok(());
                };
                let Some(payload) = update(&job.payload)? else {
                    return Ok(());
                };
                job.payload = payload;
                queue.store.save(&job).await?;
                job.id
            };
            queue.notify_work_change(&kind, &id).await;
            Ok::<(), String>(())
        });
        Ok(updated.await??)
    }

    /// Removes the jobs that were done longer ago than the queue keeps them, and returns how many.
    pub async fn trim(&self) -> usize {
        let trimmed = self.whole(|queue| async move { queue.trim().await });
        trimmed.await.unwrap_or_default()
    }
}

impl Inner {
    pub(super) fn register(
        &self,
        kind: &str,
        run: Handler,
        config: HandlerConfig,
        interval: Option<Duration>,
    ) -> Result<(), Error> {
        if kind.is_empty() {
            return Err(Error::Failed("jobs: kind must not be empty".into()));
        }
        let entry = Entry {
            run,
            timeout: match config.timeout {
                Duration::ZERO => HANDLER_TIMEOUT,
                timeout => timeout,
            },
            limit: config.max_concurrent.max(1),
            interval,
        };
        let mut state = self.state.lock();
        if state.handlers.contains_key(kind) {
            return Err(Error::Failed(format!(
                "jobs: kind already registered: {kind}"
            )));
        }
        state.handlers.insert(kind.into(), entry);
        Ok(())
    }

    pub(super) fn now(&self) -> SystemTime {
        self.clock.now()
    }

    pub(super) async fn enqueue(&self, kind: &str, options: EnqueueOptions) -> Result<Job, Error> {
        if kind.is_empty() {
            return Err(Error::Failed("jobs: kind is required".into()));
        }
        let interval = {
            let state = self.state.lock();
            let entry = state.handlers.get(kind);
            entry
                .ok_or_else(|| Error::UnknownKind(kind.into()))?
                .interval
        };
        if interval.is_some() && options.unique_key != CRON_KEY {
            return Err(Error::CronKind(kind.into()));
        }
        if let Some(why) = self.cron_left_off(kind) {
            return Err(not_armed(kind, why));
        }
        let now = self.now();
        let delay = if options.run_now {
            Duration::ZERO
        } else {
            options.delay
        };

        let _io = self.io.lock().await;
        let mut existing = None;
        if !options.unique_key.is_empty() {
            existing = self.store.load_by_key(kind, &options.unique_key).await?;
        }
        let mut job = match existing {
            None => Job {
                id: random_uuid(),
                kind: kind.into(),
                unique_key: options.unique_key,
                priority: 0,
                payload: String::new(),
                result: String::new(),
                state: State::Queued,
                attempts: 0,
                max_attempts: 0,
                scheduled_at: now,
                last_error: String::new(),
                last_diagnostic: String::new(),
                created_at: now,
                updated_at: now,
                requeued: false,
                commit_guard: Arc::default(),
            },
            Some(running) if running.state == State::Running => Job {
                requeued: true,
                ..running
            },
            Some(existing) => Job {
                result: String::new(),
                ..queued_anew(existing)
            },
        };
        job.scheduled_at = now + delay;
        job.updated_at = now;
        if !options.payload.is_empty() {
            job.payload = options.payload;
        }
        if options.priority != 0 {
            job.priority = options.priority;
        }
        if options.max_attempts != 0 {
            job.max_attempts = options.max_attempts;
        }
        self.store.save(&job).await?;
        self.notify_work_change(kind, &job.id).await;
        self.nudge();
        Ok(job)
    }

    async fn retry(&self, id: &str) -> Result<Option<Job>, String> {
        let _io = self.io.lock().await;
        let Some(existing) = self.store.load(id).await? else {
            return Ok(None);
        };
        if !matches!(existing.state, State::Failed | State::Dead) {
            return Ok(Some(existing));
        }
        let now = self.now();
        let job = Job {
            scheduled_at: now,
            updated_at: now,
            ..queued_anew(existing)
        };
        self.store.save(&job).await?;
        self.notify_change(&job.id).await;
        self.nudge();
        Ok(Some(job))
    }

    async fn cancel(&self, id: &str) {
        let Some(run) = self.state.lock().runs.get(id).cloned() else {
            return;
        };
        if run.guard.try_fence() {
            run.ctx.cancel();
        }
        run.over.done().await;
    }

    async fn remove(&self, id: &str) {
        self.cancel(id).await;
        let deleted = {
            let _io = self.io.lock().await;
            self.store.delete(id).await
        };
        match deleted {
            Ok(()) => self.notify_change(id).await,
            Err(err) => (self.log)(format!("jobs: remove {id}: {err}")),
        }
    }

    async fn trim(&self) -> usize {
        let trimmed = {
            let _io = self.io.lock().await;
            self.store.trim_done(self.now() - RETENTION).await
        };
        match trimmed {
            Ok(count) => {
                if count > 0 {
                    let kept = golang::duration_string(RETENTION);
                    (self.log)(format!(
                        "jobs: trimmed {count} completed job(s) older than {kept}"
                    ));
                }
                count
            }
            Err(err) => {
                (self.log)(format!("jobs: retention pass failed: {err}"));
                0
            }
        }
    }

    async fn notify_change(&self, id: &str) {
        let call = self.state.lock().callbacks.on_change.clone();
        if let Some(call) = call {
            call(id.into()).await;
        }
    }

    /// The runs of a cron kind are not told.
    async fn notify_work_change(&self, kind: &str, id: &str) {
        if self.cron_interval(kind).is_none() {
            self.notify_change(id).await;
        }
    }

    async fn notify_terminal_failure(&self, job: Job) {
        let call = self.state.lock().callbacks.on_terminal_failure.clone();
        if let Some(call) = call {
            call(job).await;
        }
    }

    async fn notify_success(&self, job: Job) {
        let call = self.state.lock().callbacks.on_success.clone();
        if let Some(call) = call {
            call(job).await;
        }
    }

    fn nudge(&self) {
        self.signal(Signal::Work);
    }

    fn signal(&self, signal: Signal) {
        let mut signals = self.signals.lock();
        if signals.stopped {
            return;
        }
        signals.busy.get_or_insert_with(|| self.clock.hold());
        match signal {
            Signal::Work => signals.work = true,
            Signal::Tick => signals.tick = true,
        }
        drop(signals);
        self.woken.notify_one();
    }

    /// Lets the step clock go on, unless more was asked for meanwhile.
    fn settle(&self, stopping: bool) {
        let mut signals = self.signals.lock();
        signals.stopped = stopping;
        if stopping || !(signals.work || signals.tick) {
            signals.busy = None;
        }
    }

    async fn signalled(&self) -> Signal {
        loop {
            {
                let mut signals = self.signals.lock();
                if std::mem::take(&mut signals.work) {
                    return Signal::Work;
                }
                if std::mem::take(&mut signals.tick) {
                    return Signal::Tick;
                }
            }
            self.woken.notified().await;
        }
    }

    /// Saves how a job ended. The caller still counts it as running.
    async fn finish(&self, id: &str, outcome: Result<String, Failure>) {
        let io = self.io.lock().await;
        let mut job = match self.store.load(id).await {
            Ok(Some(job)) => job,
            Ok(None) => return,
            Err(err) => {
                (self.log)(format!("jobs: reload {id} before finish: {err}"));
                return;
            }
        };
        let (result, failure) = match outcome {
            Ok(result) => (result, None),
            Err(failure) => (String::new(), Some(failure)),
        };
        if let Some(interval) = self.cron_interval(&job.kind) {
            job.result = result;
            if failure.is_none() {
                self.forget_cron_panics(&job.kind).await;
            }
            self.rearm_cron(job, interval, failure.as_ref()).await;
            return;
        }
        let requeue = job.requeued;
        match &failure {
            Some(failure) if !requeue => job = self.record_failure(job, failure).await,
            _ => {
                job.updated_at = self.now();
                job.last_error = failure.as_ref().map(Failure::to_string).unwrap_or_default();
                job.last_diagnostic = failure.as_ref().map_or("", Failure::diagnostic).into();
                if failure.is_none() {
                    job.result = result;
                    job.state = State::Done;
                }
                if requeue {
                    job.state = State::Queued;
                    job.requeued = false;
                    job.attempts = 0;
                }
                if let Err(err) = self.store.save(&job).await {
                    let state = if failure.is_some() {
                        "requeued-after-failure"
                    } else {
                        "done"
                    };
                    (self.log)(format!("jobs: persist {state} state for {id}: {err}"));
                    return;
                }
            }
        }
        drop(io);
        self.notify_change(id).await;
        if job.state == State::Dead {
            self.notify_terminal_failure(job).await;
        } else if failure.is_none() {
            self.notify_success(job).await;
        }
        if requeue {
            self.nudge();
        }
    }

    /// The caller holds the queue's lock.
    async fn record_failure(&self, mut job: Job, cause: &Failure) -> Job {
        let now = self.now();
        let limit = attempt_limit(&job);
        job.last_error = cause.to_string();
        job.last_diagnostic = cause.diagnostic().into();
        job.updated_at = now;
        let what = format!("jobs: {} ({})", job.id, job.kind);
        let attempts = job.attempts;
        if attempts >= limit {
            job.state = State::Dead;
            job.scheduled_at = now;
            (self.log)(format!("{what} dead after {attempts} attempts: {cause}"));
        } else {
            job.state = State::Failed;
            job.scheduled_at = now + backoff(attempts);
            let next = golang::rfc3339(job.scheduled_at);
            (self.log)(format!(
                "{what} failed (attempt {attempts}/{limit}), retry at {next}: {cause}"
            ));
        }
        if let Err(err) = self.store.save(&job).await {
            let id = &job.id;
            (self.log)(format!("jobs: persist failure state for {id}: {err}"));
        }
        job
    }

    /// The caller holds the queue's lock.
    async fn record_permanent_failure(&self, mut job: Job, cause: &Error) -> Job {
        let now = self.now();
        job.state = State::Dead;
        job.last_error = cause.to_string();
        job.last_diagnostic = String::new();
        job.scheduled_at = now;
        job.updated_at = now;
        let (id, kind) = (&job.id, &job.kind);
        (self.log)(format!(
            "jobs: {id} ({kind}) dead, cannot be retried: {cause}"
        ));
        if let Err(err) = self.store.save(&job).await {
            (self.log)(format!("jobs: persist permanent failure for {id}: {err}"));
        }
        job
    }

    /// Whether the kind may run one more job, which then counts as running.
    fn claim(&self, job: &Job) -> Result<Option<(Entry, Arc<ActiveRun>)>, Error> {
        if self.cron_left_off(&job.kind).is_some() {
            return Ok(None);
        }
        let mut state = self.state.lock();
        let Some(entry) = state.handlers.get(&job.kind).cloned() else {
            return Err(Error::UnknownKind(job.kind.clone()));
        };
        let inflight = state.inflight.entry(job.kind.clone()).or_default();
        if *inflight >= entry.limit {
            return Ok(None);
        }
        *inflight += 1;
        let run = Arc::new(ActiveRun {
            ctx: CancelCtx::background(),
            guard: Arc::default(),
            over: CancelCtx::background(),
        });
        state.runs.insert(job.id.clone(), run.clone());
        Ok(Some((entry, run)))
    }

    fn give_back(&self, job: &Job) {
        let mut state = self.state.lock();
        state.runs.remove(&job.id);
        if let Some(inflight) = state.inflight.get_mut(&job.kind) {
            *inflight -= 1;
        }
    }

    /// Counts the job whose panic stopped the daemon as failed, before the jobs that merely ran then are queued again.
    async fn count_panicked_job(&self, same_build: bool) {
        let dir = self.data_dir.clone();
        let panicked = files::run(move |fs| panics::read(fs, dir.as_ref())).await;
        match panicked {
            Ok(None) => return,
            Ok(Some(panicked)) => match self.store.load(&panicked.job).await {
                Ok(Some(job)) if job.state == State::Running => {
                    if same_build && self.cron_interval(&job.kind).is_some() {
                        self.count_cron_panic(&job.kind, &panicked.error).await;
                    }
                    let failure = Failure::from(panicked.error);
                    self.finish(&panicked.job, Err(failure)).await;
                }
                Ok(_) => {}
                Err(err) => {
                    let id = panicked.job;
                    (self.log)(format!("jobs: load {id}, which a panic stopped: {err}"));
                    return;
                }
            },
            Err(err) => (self.log)(format!("jobs: read which job a panic stopped: {err}")),
        }
        let dir = self.data_dir.clone();
        let cleared = files::run(move |fs| panics::clear(fs, dir.as_ref())).await;
        if let Err(err) = cleared {
            (self.log)(format!("jobs: forget which job a panic stopped: {err}"));
        }
    }

    async fn stop(&self) {
        let mut turn = self.turn.lock().await;
        if turn.token.is_none() {
            return;
        }
        turn.stopped = true;
        self.done.cancel();
        self.loop_over.done().await;
        self.life.end();
        let still = |_: &str| {
            let running = self.life.stragglers();
            (self.log)(format!("jobs: the stop still waits for: {running}"));
        };
        self.life.wait(still).await;
        if let Some(token) = turn.token.take() {
            self.store.release_lock(token).await;
        }
    }
}

impl Queue {
    /// A start that meets another start or a stop has nothing to wait for: the runner starts once.
    async fn start(self) -> Result<(), String> {
        let turn = self.turn.try_lock().ok();
        let turn = turn.filter(|turn| !turn.stopped && turn.token.is_none());
        let Some(mut turn) = turn else {
            return Err("jobs: runner already started".into());
        };
        let token = match self.store.init().await {
            Ok(()) => self.store.acquire_lock().await,
            Err(err) => Err(format!("jobs: init store: {err}")),
        };
        self.state.lock().start_error = token.as_ref().err().cloned();
        turn.token = Some(token?);

        let same_build = self.read_cron_panics().await;
        self.count_panicked_job(same_build).await;
        let recovered = {
            let _io = self.io.lock().await;
            self.store.recover_orphans(self.now()).await
        };
        match recovered {
            Ok(0) => {}
            Ok(count) => (self.log)(format!("jobs: recovered {count} orphan running job(s)")),
            Err(err) => (self.log)(format!("jobs: recover orphan running jobs: {err}")),
        }
        self.arm_cron().await;

        let mut signals = self.signals.lock();
        signals.busy.get_or_insert_with(|| self.clock.hold());
        drop(signals);
        self.life.go("jobs-loop", self.clone().run());
        self.life.go("jobs-retention", self.clone().run_retention());
        Ok(())
    }

    fn poll_later(&self) -> FuncTimer {
        let queue = self.clone();
        let tick = move || -> BoxFuture<()> { Box::pin(async move { queue.signal(Signal::Tick) }) };
        let life = &self.life;
        life.after_func(&self.clock, POLL_TIMER, POLL_INTERVAL, tick)
    }

    async fn run(self) {
        let mut poll = self.poll_later();
        let mut next_due = None;
        let mut woken = true;
        loop {
            self.retry_cron_arming().await;
            if woken || next_due.is_none_or(|due| self.now() >= due) {
                next_due = self.dispatch_until_idle().await;
            }
            self.settle(false);
            let signal = tokio::select! {
                biased;
                _ = self.done.done() => break,
                signal = self.signalled() => signal,
            };
            woken = signal == Signal::Work;
            if signal == Signal::Tick {
                poll = self.poll_later();
            }
        }
        drop(poll);
        self.settle(true);
        self.loop_over.cancel();
    }

    /// Returns when the next job is due. None asks for a look at the next poll.
    async fn dispatch_until_idle(&self) -> Option<SystemTime> {
        loop {
            if self.done.err().is_some() {
                return None;
            }
            match self.dispatch().await {
                Ok(true) => {}
                Ok(false) => break,
                Err(err) => {
                    (self.log)(format!("jobs: dispatch pass: {err}"));
                    return None;
                }
            }
        }
        match self.store.next_scheduled().await {
            Ok(next) => Some(next.unwrap_or_else(far_future)),
            Err(err) => {
                (self.log)(format!("jobs: reading the next scheduled job: {err}"));
                None
            }
        }
    }

    /// Starts what may run now, and returns whether it changed anything.
    async fn dispatch(&self) -> Result<bool, String> {
        let io = self.io.lock().await;
        let now = self.now();
        let eligible = self.store.eligible(now, ELIGIBLE_PAGE).await?;
        if eligible.len() >= ELIGIBLE_PAGE {
            (self.log)(format!(
                "jobs: eligible page full at limit {ELIGIBLE_PAGE}; the queue is backlogged and this pass sees only the first {ELIGIBLE_PAGE}"
            ));
        }
        let (mut launch, mut dead) = (Vec::new(), Vec::new());
        for mut job in eligible {
            if job.state == State::Failed && job.attempts >= attempt_limit(&job) {
                continue;
            }
            let (entry, run) = match self.claim(&job) {
                Ok(Some(claimed)) => claimed,
                Ok(None) => continue,
                Err(unknown) => {
                    dead.push(self.record_permanent_failure(job, &unknown).await);
                    continue;
                }
            };
            job.state = State::Running;
            job.attempts += 1;
            job.requeued = false;
            job.updated_at = now;
            if let Err(err) = self.store.save(&job).await {
                let id = &job.id;
                (self.log)(format!("jobs: persist running state for {id}: {err}"));
                self.give_back(&job);
                run.over.cancel();
                continue;
            }
            launch.push((job, entry, run));
        }
        drop(io);

        let changed = !launch.is_empty() || !dead.is_empty();
        for job in &dead {
            self.notify_change(&job.id).await;
        }
        for (job, ..) in &launch {
            self.notify_work_change(&job.kind, &job.id).await;
        }
        for job in dead {
            self.notify_terminal_failure(job).await;
        }
        for (job, entry, run) in launch {
            let name = format!("job {}", job.kind);
            let busy = self.clock.hold_for(&name);
            let running = self.clone().execute(job, entry, run, busy);
            self.life.go(&name, running);
        }
        Ok(changed)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it limits a handler, which may wait for a process or a socket"
    )]
    async fn execute(self, job: Job, entry: Entry, run: Arc<ActiveRun>, _busy: Hold) {
        let given = Job {
            commit_guard: run.guard.clone(),
            ..job.clone()
        };
        let (handler, ctx) = (entry.run, run.ctx.clone());
        let work = panics::as_job(job.id.clone(), async move { handler(ctx, given).await });
        tokio::pin!(work);
        let outcome = tokio::select! {
            biased;
            outcome = &mut work => outcome,
            () = tokio::time::sleep(entry.timeout) => {
                if run.guard.try_fence() {
                    let limit = golang::duration_string(entry.timeout);
                    run.ctx.cancel_cause(CtxError::Cause(format!(
                        "jobs: {} handler ran past its {limit} timeout: {}",
                        job.kind,
                        CtxError::DeadlineExceeded
                    )));
                }
                work.await
            }
        };
        run.ctx.cancel();
        self.finish(&job.id, outcome).await;
        self.give_back(&job);
        run.over.cancel();
        self.nudge();
    }

    async fn run_retention(self) {
        let mut trim = self.clock.new_timer(TRIM_TIMER, TRIM_INTERVAL);
        loop {
            tokio::select! {
                biased;
                _ = self.done.done() => return,
                _ = trim.fired() => {}
            }
            trim.reset(TRIM_INTERVAL);
            self.trim().await;
        }
    }
}

fn queued_anew(job: Job) -> Job {
    Job {
        state: State::Queued,
        attempts: 0,
        last_error: String::new(),
        last_diagnostic: String::new(),
        requeued: false,
        ..job
    }
}

fn attempt_limit(job: &Job) -> i64 {
    if job.max_attempts > 0 {
        job.max_attempts
    } else {
        MAX_ATTEMPTS
    }
}

/// How long a job waits after that many attempts.
pub(super) fn backoff(attempts: i64) -> Duration {
    let doublings = u32::try_from(attempts - 1).unwrap_or_default().min(31);
    BACKOFF_BASE.saturating_mul(1 << doublings).min(BACKOFF_CAP)
}

/// Past any job. 9999-01-01.
fn far_future() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(253_370_764_800)
}

fn random_uuid() -> String {
    let mut bytes = random::bytes(16);
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let parts = [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ];
    parts.join("-")
}
