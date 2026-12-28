use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::clock::FuncTimer;
use attn_rt::{BoxFuture, CancelCtx, Clock, CtxError, Hold, Lifetime, files, golang, panics};
use tokio::sync::{Notify, oneshot};

use super::cron::{CRON_KEY, PendingArm, not_armed};
use super::cron_panics::CronPanics;
use super::transitions::{attempt_limit, cron_ended, ended, recovered, refused, retried, started};
use super::{CommitGuard, Error, Failure, Job, NewJob, State, Store, Which};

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
    followers: HashMap<String, oneshot::Sender<Job>>,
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

/// A job that somebody waits for.
pub struct Followed {
    told: oneshot::Receiver<Job>,
    of: Option<(Queue, String)>,
}

impl Followed {
    /// For where no queue runs.
    pub fn nothing() -> Followed {
        let (_, told) = oneshot::channel();
        Followed { told, of: None }
    }

    /// The job as its first run left it. None when nobody can tell, such as when the queue stopped before that.
    pub async fn ended(mut self) -> Option<Job> {
        (&mut self.told).await.ok()
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        if let Some((queue, id)) = &self.of {
            queue.state.lock().followers.remove(id);
        }
    }
}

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

    /// Looks at the queue now, for whoever saved a job in it together with a change of its own.
    pub fn wake(&self) {
        if let Some(queue) = &self.0 {
            queue.nudge();
        }
    }

    /// Follows a job to the end of its first run. Call it before the job is saved.
    pub fn follow(&self, id: &str) -> Followed {
        let Some(queue) = &self.0 else {
            return Followed::nothing();
        };
        let (tell, told) = oneshot::channel();
        let mut state = queue.state.lock();
        if queue.done.err().is_none() {
            state.followers.insert(id.into(), tell);
        }
        drop(state);
        Followed {
            told,
            of: Some((queue.clone(), id.into())),
        }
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
            match queue.store.load_by_key(&kind, &unique_key).await {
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
            let change = move |job: Option<Job>| {
                let Some(job) = job else { return Ok(None) };
                let payload = update(&job.payload)?;
                Ok(payload.map(|payload| Job { payload, ..job }))
            };
            let entry = Which::key(&kind, &unique_key);
            if let Some(job) = queue.store.change(entry, Box::new(change)).await? {
                queue.notify_work_change(&kind, &job.id).await;
            }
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
        let asked = NewJob::new(kind, options);
        let entry = asked.entry();
        let change = move |existing| Ok(Some(asked.over(existing, now)));
        let saved = self.store.change(entry, Box::new(change)).await?;
        let job = saved.expect("asking for a job always saves it");
        self.notify_work_change(kind, &job.id).await;
        self.nudge();
        Ok(job)
    }

    async fn retry(&self, id: &str) -> Result<Option<Job>, String> {
        let now = self.now();
        let change = move |job: Option<Job>| Ok(job.and_then(|job| retried(job, now)));
        let Some(job) = self.store.change(Which::id(id), Box::new(change)).await? else {
            return self.store.load(id).await;
        };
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
        match self.store.delete(id).await {
            Ok(()) => {
                self.state.lock().followers.remove(id);
                self.notify_change(id).await;
            }
            Err(err) => (self.log)(format!("jobs: remove {id}: {err}")),
        }
    }

    async fn trim(&self) -> usize {
        match self.store.trim_done(self.now() - RETENTION).await {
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
    async fn finish(&self, id: &str, kind: &str, outcome: Result<String, Failure>) {
        if let Some(interval) = self.cron_interval(kind) {
            return self.finish_cron(id, kind, interval, outcome).await;
        }
        let now = self.now();
        let failure = outcome.as_ref().err().cloned();
        let change = move |job: Option<Job>| Ok(job.map(|job| ended(job, outcome, now)));
        let job = match self.store.change(Which::id(id), Box::new(change)).await {
            Ok(Some(job)) => job,
            unsaved => {
                if let Err(err) = unsaved {
                    (self.log)(format!("jobs: save how {id} ({kind}) ended: {err}"));
                }
                self.state.lock().followers.remove(id);
                return;
            }
        };
        if let Some(failure) = &failure {
            self.log_failure(&job, failure);
        }
        self.notify_change(id).await;
        self.tell_follower(&job);
        if job.state == State::Dead {
            self.notify_terminal_failure(job).await;
        } else if failure.is_none() {
            self.notify_success(job).await;
        }
    }

    fn tell_follower(&self, job: &Job) {
        let follower = self.state.lock().followers.remove(&job.id);
        if let Some(follower) = follower {
            let _ = follower.send(job.clone());
        }
    }

    fn log_failure(&self, job: &Job, cause: &Failure) {
        let what = format!("jobs: {} ({})", job.id, job.kind);
        let next = golang::rfc3339(job.scheduled_at);
        let attempts = job.attempts;
        let limit = attempt_limit(job);
        (self.log)(match job.state {
            State::Dead => format!("{what} dead after {attempts} attempts: {cause}"),
            State::Failed => {
                format!("{what} failed (attempt {attempts}/{limit}), retry at {next}: {cause}")
            }
            _ if cause.is_not_now() => format!("{what} not now, again at {next}: {cause}"),
            _ => format!("{what} failed and was asked for again, next at {next}: {cause}"),
        });
    }

    async fn finish_cron(
        &self,
        id: &str,
        kind: &str,
        interval: Duration,
        outcome: Result<String, Failure>,
    ) {
        let now = self.now();
        let failure = outcome.as_ref().err().cloned();
        if failure.is_none() {
            self.forget_cron_panics(kind).await;
        }
        let change =
            move |job: Option<Job>| Ok(job.map(|job| cron_ended(job, outcome, interval, now)));
        match self.store.change(Which::id(id), Box::new(change)).await {
            Ok(Some(job)) => {
                if let Some(failure) = failure {
                    let next = golang::rfc3339(job.scheduled_at);
                    (self.log)(format!(
                        "jobs: cron {kind} failed, next fire at {next}: {failure}"
                    ));
                }
            }
            Ok(None) => {}
            Err(err) => (self.log)(format!(
                "jobs: CRON {kind} DID NOT RE-ARM: {err} — it will not fire again until the daemon restarts"
            )),
        }
    }

    async fn record_permanent_failure(&self, id: &str, cause: &Error) -> Option<Job> {
        let (now, why) = (self.now(), cause.to_string());
        let change = move |job: Option<Job>| {
            let waiting = job.filter(|job| matches!(job.state, State::Queued | State::Failed));
            Ok(waiting.map(|job| refused(job, why, now)))
        };
        match self.store.change(Which::id(id), Box::new(change)).await {
            Ok(Some(job)) => {
                let kind = &job.kind;
                (self.log)(format!(
                    "jobs: {id} ({kind}) dead, cannot be retried: {cause}"
                ));
                self.tell_follower(&job);
                Some(job)
            }
            Ok(None) => None,
            Err(err) => {
                (self.log)(format!("jobs: persist permanent failure for {id}: {err}"));
                None
            }
        }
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
        let ending = state.runs.contains_key(&job.id);
        let inflight = state.inflight.entry(job.kind.clone()).or_default();
        if ending || *inflight >= entry.limit {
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

    /// Queues the jobs that ran when the daemon went away. Only the one whose panic stopped it has used an attempt.
    async fn recover(&self, same_build: bool) {
        let dir = self.data_dir.clone();
        let panicked = files::run(move |fs| panics::read(fs, dir.as_ref())).await;
        let panicked = panicked.unwrap_or_else(|err| {
            (self.log)(format!("jobs: read which job a panic stopped: {err}"));
            None
        });
        if let Some(panicked) = &panicked
            && same_build
        {
            self.count_panic_of_cron(&panicked.job, &panicked.error)
                .await;
        }
        let crons: HashMap<String, Duration> = {
            let state = self.state.lock();
            let crons = state.handlers.iter();
            crons
                .filter_map(|(kind, entry)| Some((kind.clone(), entry.interval?)))
                .collect()
        };
        let (now, stopped_it) = (self.now(), panicked.clone());
        let recover = move |job: Job| match &stopped_it {
            Some(panicked) if panicked.job == job.id => {
                let failed = Err(Failure::from(panicked.error.clone()));
                match crons.get(&job.kind) {
                    Some(interval) => cron_ended(job, failed, *interval, now),
                    None => ended(job, failed, now),
                }
            }
            _ => recovered(job, now),
        };
        match self.store.change_running(Box::new(recover)).await {
            Ok(0) => {}
            Ok(count) => (self.log)(format!("jobs: recovered {count} orphan running job(s)")),
            Err(err) => {
                return (self.log)(format!("jobs: recover orphan running jobs: {err}"));
            }
        }
        if let Some(panicked) = panicked {
            self.tell_of_panicked(&panicked.job, &Failure::from(panicked.error))
                .await;
        }
        let dir = self.data_dir.clone();
        let cleared = files::run(move |fs| panics::clear(fs, dir.as_ref())).await;
        if let Err(err) = cleared {
            (self.log)(format!("jobs: forget which job a panic stopped: {err}"));
        }
    }

    /// The daemon can stop here too, and then the next start tells it again.
    async fn tell_of_panicked(&self, id: &str, failure: &Failure) {
        match self.store.load(id).await {
            Ok(Some(job)) => {
                self.log_failure(&job, failure);
                self.notify_work_change(&job.kind, id).await;
                if job.state == State::Dead {
                    self.notify_terminal_failure(job).await;
                }
            }
            Ok(None) => {}
            Err(err) => (self.log)(format!("jobs: load {id}, which a panic stopped: {err}")),
        }
    }

    async fn count_panic_of_cron(&self, id: &str, error: &str) {
        match self.store.load(id).await {
            Ok(Some(job))
                if job.state == State::Running && self.cron_interval(&job.kind).is_some() =>
            {
                self.count_cron_panic(&job.kind, error).await;
            }
            Ok(_) => {}
            Err(err) => (self.log)(format!("jobs: load {id}, which a panic stopped: {err}")),
        }
    }

    /// No job starts any more, and one that runs may follow one that waits.
    fn leave_followers_of_waiting_jobs(&self) {
        let mut state = self.state.lock();
        let Registry {
            followers, runs, ..
        } = &mut *state;
        followers.retain(|id, _| runs.contains_key(id));
    }

    async fn stop(&self) {
        let mut turn = self.turn.lock().await;
        if turn.token.is_none() {
            return;
        }
        turn.stopped = true;
        self.done.cancel();
        self.loop_over.done().await;
        self.leave_followers_of_waiting_jobs();
        self.life.end();
        let still = |_: &str| {
            let running = self.life.stragglers();
            (self.log)(format!("jobs: the stop still waits for: {running}"));
        };
        self.life.wait(still).await;
        self.state.lock().followers.clear();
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
        self.recover(same_build).await;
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
        let now = self.now();
        let eligible = self.store.eligible(now, ELIGIBLE_PAGE).await?;
        if eligible.len() >= ELIGIBLE_PAGE {
            (self.log)(format!(
                "jobs: eligible page full at limit {ELIGIBLE_PAGE}; the queue is backlogged and this pass sees only the first {ELIGIBLE_PAGE}"
            ));
        }
        let (mut launch, mut dead) = (Vec::new(), Vec::new());
        for job in eligible {
            if started(job.clone(), now).is_none() {
                continue;
            }
            let (entry, run) = match self.claim(&job) {
                Ok(Some(claimed)) => claimed,
                Ok(None) => continue,
                Err(unknown) => {
                    dead.extend(self.record_permanent_failure(&job.id, &unknown).await);
                    continue;
                }
            };
            let start = move |job: Option<Job>| Ok(job.and_then(|job| started(job, now)));
            let id = Which::id(&job.id);
            match self.store.change(id, Box::new(start)).await {
                Ok(Some(job)) => launch.push((job, entry, run)),
                outcome => {
                    if let Err(err) = outcome {
                        let id = &job.id;
                        (self.log)(format!("jobs: persist running state for {id}: {err}"));
                    }
                    self.give_back(&job);
                    run.over.cancel();
                }
            }
        }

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
        self.finish(&job.id, &job.kind, outcome).await;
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

/// Past any job. 9999-01-01.
fn far_future() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(253_370_764_800)
}
