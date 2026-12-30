#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime, socket, and filesystem primitives directly"
)]
#![expect(
    clippy::print_stdout,
    reason = "subprocess test role reports output over stdout"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod world;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;
use std::time::{Duration, SystemTime};

use attn_machine::jobs::{
    Change, DirLock, EnqueueOptions, Error, Failure, Handler, HandlerConfig, Job, NewJob, Options,
    RETENTION, Runner, State, Store, TRIM_INTERVAL, Which, encode,
};
use attn_rt::files::here;
use attn_rt::{BoxFuture, CancelCtx, Clock, golang, panics};
use parking_lot::Mutex;
use tokio::sync::{Notify, mpsc, oneshot};
use world::{soon, step_clock};

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);

#[derive(Default)]
struct Kept {
    jobs: BTreeMap<String, Job>,
    locked: bool,
    /// What somebody else saves right after the queue's next read.
    meanwhile: Option<Box<dyn FnOnce(&mut BTreeMap<String, Job>) + Send>>,
}

impl Kept {
    fn was_read(&mut self) {
        if let Some(save) = self.meanwhile.take() {
            save(&mut self.jobs);
        }
    }
}

/// Outlives the runners that a test starts on it.
#[derive(Clone, Default)]
struct Memory(Arc<Mutex<Kept>>);

impl Memory {
    fn with<T: Send + 'static>(&self, work: impl FnOnce(&mut Kept) -> T) -> BoxFuture<T> {
        let done = work(&mut self.0.lock());
        Box::pin(std::future::ready(done))
    }

    fn change(&self, id: &str, change: impl FnOnce(&mut Job)) {
        change(self.0.lock().jobs.get_mut(id).unwrap());
    }
}

fn waits(job: &Job) -> bool {
    matches!(job.state, State::Queued | State::Failed)
}

impl Store for Memory {
    fn init(&self) -> BoxFuture<Result<(), String>> {
        self.with(|_| Ok(()))
    }

    fn acquire_lock(&self) -> BoxFuture<Result<String, String>> {
        self.with(|kept| {
            if std::mem::replace(&mut kept.locked, true) {
                return Err("held".into());
            }
            Ok("token".into())
        })
    }

    fn release_lock(&self, token: String) -> BoxFuture<()> {
        assert_eq!(token, "token");
        self.with(|kept| kept.locked = false)
    }

    fn change_running(
        &self,
        mut change: Box<dyn FnMut(Job) -> Job + Send>,
    ) -> BoxFuture<Result<usize, String>> {
        self.with(|kept| {
            let running = kept.jobs.values_mut();
            let running = running.filter(|job| job.state == State::Running);
            let changed = running.map(|job| *job = change(job.clone()));
            Ok(changed.count())
        })
    }

    fn load(&self, id: &str) -> BoxFuture<Result<Option<Job>, String>> {
        self.with(|kept| {
            let job = kept.jobs.get(id).cloned();
            kept.was_read();
            Ok(job)
        })
    }

    fn load_by_key(&self, kind: &str, key: &str) -> BoxFuture<Result<Option<Job>, String>> {
        self.with(|kept| {
            let mut jobs = kept.jobs.values();
            Ok(jobs
                .find(|job| job.kind == kind && job.unique_key == key)
                .cloned())
        })
    }

    fn change(&self, which: Which, change: Change) -> BoxFuture<Result<Option<Job>, String>> {
        self.with(|kept| {
            let mut jobs = kept.jobs.values();
            let now = jobs.find(|job| match &which {
                Which::Id(id) => job.id == *id,
                Which::Key { kind, unique_key } => {
                    job.kind == *kind && job.unique_key == *unique_key
                }
            });
            let changed = change(now.cloned())?;
            if let Some(job) = &changed {
                kept.jobs.insert(job.id.clone(), job.clone());
            }
            kept.was_read();
            Ok(changed)
        })
    }

    fn delete(&self, id: &str) -> BoxFuture<Result<(), String>> {
        self.with(|kept| {
            kept.jobs.remove(id);
            Ok(())
        })
    }

    fn list(&self) -> BoxFuture<Result<Vec<Job>, String>> {
        self.with(|kept| Ok(kept.jobs.values().cloned().collect()))
    }

    fn eligible(&self, now: SystemTime, limit: usize) -> BoxFuture<Result<Vec<Job>, String>> {
        self.with(|kept| {
            let due = kept.jobs.values();
            let due = due.filter(|job| waits(job) && job.scheduled_at <= now);
            let mut due: Vec<Job> = due.cloned().collect();
            due.sort_by_key(|job| (-job.priority, job.scheduled_at));
            due.truncate(limit);
            kept.was_read();
            Ok(due)
        })
    }

    fn next_scheduled(&self) -> BoxFuture<Result<Option<SystemTime>, String>> {
        self.with(|kept| {
            let waiting = kept.jobs.values().filter(|job| waits(job));
            Ok(waiting.map(|job| job.scheduled_at).min())
        })
    }

    fn trim_done(&self, cutoff: SystemTime) -> BoxFuture<Result<usize, String>> {
        self.with(|kept| {
            let before = kept.jobs.len();
            kept.jobs
                .retain(|_, job| job.state != State::Done || job.updated_at >= cutoff);
            Ok(before - kept.jobs.len())
        })
    }
}

fn runner_in(store: &Memory, clock: Clock, data_dir: &str) -> Runner {
    Runner::new(Options {
        store: Some(Arc::new(store.clone())),
        data_dir: data_dir.into(),
        build: "build".into(),
        log: Arc::new(|_| {}),
        clock,
    })
}

fn runner(store: &Memory, clock: Clock) -> Runner {
    runner_in(store, clock, "/nonexistent")
}

fn handler<F: Future<Output = Result<String, Failure>> + Send + 'static>(
    run: impl Fn(CancelCtx, Job) -> F + Send + Sync + 'static,
) -> Handler {
    Arc::new(move |ctx, job| Box::pin(run(ctx, job)))
}

fn nothing() -> Handler {
    handler(|_, _| async { Ok(String::new()) })
}

fn failing(why: &'static str) -> Handler {
    handler(move |_, _| async move { Err(Failure::from(why).with_diagnostic("it said so")) })
}

fn named(name: &str, priority: i64, delay: Duration) -> EnqueueOptions {
    EnqueueOptions {
        payload: encode(&name).unwrap(),
        priority,
        delay,
        ..EnqueueOptions::default()
    }
}

async fn job(runner: &Runner, id: &str) -> Job {
    runner.get(id).await.unwrap().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn due_jobs_run_by_priority_and_then_each_at_the_moment_it_was_scheduled_for() {
    let mut clock = step_clock().await;
    let runner = runner(&Memory::default(), clock.clock());
    let ran: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = ran.clone();
    let append = handler(move |_, job| {
        log.lock().push(job.decode_payload().unwrap());
        async { Ok("7".into()) }
    });
    runner.register("ordered", append).unwrap();
    for options in [
        named("later", 9, 2 * SECOND),
        named("low", 1, Duration::ZERO),
        named("high", 9, Duration::ZERO),
    ] {
        runner.enqueue("ordered", options).await.unwrap();
    }
    let took = || std::mem::take(&mut *ran.lock());
    runner.start().await.unwrap();
    clock.settled().await;
    assert_eq!(took(), ["high", "low"]);
    let now = named("now", 0, Duration::ZERO);
    let now = runner.enqueue("ordered", now).await.unwrap();
    clock.settled().await;
    assert_eq!(took(), ["now"]);
    let done = job(&runner, &now.id).await;
    assert_eq!((done.state, &done.result[..]), (State::Done, "7"));
    for (runs, by) in [(0, SECOND), (1, SECOND), (0, HOUR)] {
        clock.armed("jobs-poll").await;
        clock.advance(by).await;
        clock.settled().await;
        assert_eq!(took().len(), runs);
    }
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_unique_job_enqueued_while_it_runs_runs_once_more() {
    let mut clock = step_clock().await;
    let runner = runner(&Memory::default(), clock.clock());
    let (started, mut starts) = mpsc::unbounded_channel();
    let finish = Arc::new(Notify::new());
    let gate = finish.clone();
    let keep = handler(move |_, _| {
        let (started, gate) = (started.clone(), gate.clone());
        async move {
            started.send(()).unwrap();
            gate.notified().await;
            Ok(String::new())
        }
    });
    runner.register("keep", keep).unwrap();
    runner.start().await.unwrap();
    let all = || EnqueueOptions {
        unique_key: "all".into(),
        ..EnqueueOptions::default()
    };
    let first = runner.enqueue("keep", all()).await.unwrap();
    soon("the first pass", starts.recv()).await.unwrap();
    for _ in 0..3 {
        let again = runner.enqueue("keep", all()).await.unwrap();
        assert_eq!((again.id, again.requeued), (first.id.clone(), true));
    }
    finish.notify_one();
    soon("the second pass", starts.recv()).await.unwrap();
    finish.notify_one();
    clock.settled().await;
    assert_eq!(job(&runner, &first.id).await.state, State::Done);
    assert!(starts.try_recv().is_err(), "a third pass");
    runner.stop().await;
}

fn asked(payload: &str) -> EnqueueOptions {
    EnqueueOptions {
        unique_key: "all".into(),
        ..named(payload, 0, Duration::ZERO)
    }
}

/// Another transaction asks for the job again right after the queue's next read.
fn ask_meanwhile(store: &Memory, clock: &Clock, payload: &str) {
    let (asked, now) = (NewJob::new("keep", asked(payload)), clock.now());
    store.0.lock().meanwhile = Some(Box::new(move |jobs| {
        let entry = jobs.values().next().cloned();
        let entry = asked.over(entry, now);
        jobs.insert(entry.id.clone(), entry);
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_another_change_saved_while_the_job_starts_or_ends_is_not_lost() {
    let mut clock = step_clock().await;
    let store = Memory::default();
    let runner = runner(&store, clock.clock());
    let (told, mut ran) = mpsc::unbounded_channel();
    let (kept, now) = (store.clone(), clock.clock());
    let keep = handler(move |_, job| {
        let payload: String = job.decode_payload().unwrap();
        if payload == "at the start" {
            ask_meanwhile(&kept, &now, "at the end");
        }
        told.send(payload).unwrap();
        async { Ok(String::new()) }
    });
    runner.register("keep", keep).unwrap();
    runner.enqueue("keep", asked("first")).await.unwrap();
    ask_meanwhile(&store, &clock.clock(), "at the start");
    runner.start().await.unwrap();
    clock.settled().await;
    runner.wake();
    clock.settled().await;
    let ran: Vec<String> = std::iter::from_fn(|| ran.try_recv().ok()).collect();
    assert_eq!(ran, ["at the start", "at the end"]);
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_job_waits_longer_each_time_and_dies_after_its_last_attempt() {
    let mut clock = step_clock().await;
    let runner = runner(&Memory::default(), clock.clock());
    runner.register("bad", failing("boom")).unwrap();
    let (told, mut dead) = mpsc::unbounded_channel();
    runner.on_terminal_failure(Arc::new(move |job| {
        told.send(job.id).unwrap();
        Box::pin(std::future::ready(()))
    }));
    runner.start().await.unwrap();
    let id = runner.enqueue("bad", EnqueueOptions::default()).await;
    let id = id.unwrap().id;
    for (attempt, minutes) in [(1, 1), (2, 2), (3, 4), (4, 8)] {
        clock.settled().await;
        let failed = job(&runner, &id).await;
        assert_eq!((failed.state, failed.attempts), (State::Failed, attempt));
        assert_eq!(failed.scheduled_at, clock.clock().now() + minutes * MINUTE);
        clock.armed("jobs-poll").await;
        clock.advance(minutes * MINUTE).await;
    }
    clock.settled().await;
    let last = job(&runner, &id).await;
    assert_eq!((last.state, last.attempts), (State::Dead, 5));
    assert_eq!(last.last_error, "boom");
    assert_eq!(last.last_diagnostic, "it said so");
    assert_eq!(dead.try_recv().unwrap(), id);
    let queued = runner.retry(&id).await.unwrap().unwrap();
    assert_eq!((queued.state, queued.attempts), (State::Queued, 0));
    clock.settled().await;
    assert_eq!(job(&runner, &id).await.state, State::Failed);
    runner.remove(&id).await;
    assert!(runner.get(&id).await.unwrap().is_none());
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_cron_kind_fires_again_after_each_interval() {
    let mut clock = step_clock().await;
    let runner = runner(&Memory::default(), clock.clock());
    let fires = Arc::new(AtomicUsize::new(0));
    let fired = fires.clone();
    let tick = handler(move |_, _| {
        fired.fetch_add(1, Ordering::Relaxed);
        async { Err("tick failed".into()) }
    });
    let config = HandlerConfig::default();
    runner
        .register_cron("heartbeat", MINUTE, tick, config)
        .unwrap();
    runner.start().await.unwrap();
    for fire in 1..=7 {
        clock.settled().await;
        clock.armed("jobs-poll").await;
        clock.advance(MINUTE).await;
        clock.settled().await;
        assert_eq!(fires.load(Ordering::Relaxed), fire);
        let entry = runner.cron_entry("heartbeat").await.unwrap().unwrap();
        assert_eq!(entry.state, State::Queued);
        assert_eq!(entry.scheduled_at, clock.clock().now() + MINUTE);
        assert_eq!(entry.last_error, "tick failed");
    }
    assert!(runner.list().await.unwrap().is_empty());
    let direct = runner.enqueue("heartbeat", EnqueueOptions::default()).await;
    assert_eq!(direct.unwrap_err(), Error::CronKind("heartbeat".into()));
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_a_cron_schedule_pulls_in_a_shorter_one_and_revives_a_dead_entry() {
    let mut clock = step_clock().await;
    let store = Memory::default();
    let mut ids = Vec::new();
    let mut entry_after = async |interval| {
        let runner = runner(&store, clock.clock());
        let config = HandlerConfig::default();
        runner
            .register_cron("heartbeat", interval, nothing(), config)
            .unwrap();
        runner.start().await.unwrap();
        clock.settled().await;
        let entry = runner.cron_entry("heartbeat").await.unwrap().unwrap();
        runner.stop().await;
        let wait = entry.scheduled_at.duration_since(clock.clock().now());
        clock.advance(MINUTE).await;
        ids.push(entry.id);
        golang::duration_string(wait.unwrap())
    };
    assert_eq!(entry_after(HOUR).await, "1h0m0s");
    assert_eq!(entry_after(HOUR).await, "59m0s");
    assert_eq!(entry_after(2 * HOUR).await, "58m0s");
    assert_eq!(entry_after(10 * MINUTE).await, "10m0s");
    let id = store.0.lock().jobs.keys().next().unwrap().clone();
    store.change(&id, |job| job.state = State::Dead);
    assert_eq!(entry_after(10 * MINUTE).await, "10m0s");
    assert_eq!(ids, vec![id; 5]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_job_saves_what_it_was_committing_and_commits_nothing_after() {
    let clock = step_clock().await;
    let runner = runner(&Memory::default(), clock.clock());
    let (said, mut says) = mpsc::unbounded_channel();
    let finish = Arc::new(Notify::new());
    let gate = finish.clone();
    let waiting = said.clone();
    let commits = handler(move |ctx, job| {
        let (said, gate) = (said.clone(), gate.clone());
        async move {
            let committing = job.commit_guard.enter().ok_or("cancelled at once")?;
            said.send("committing").unwrap();
            gate.notified().await;
            assert!(ctx.err().is_none(), "cancelled while it commits");
            drop(committing);
            Ok(String::new())
        }
    });
    runner.register("commits", commits).unwrap();
    let waits = handler(move |ctx, job| {
        waiting.send("waiting").unwrap();
        async move {
            let ended = ctx.done().await;
            match job.commit_guard.enter() {
                None => Err(format!("no commit: {ended}").into()),
                Some(_) => Ok(String::new()),
            }
        }
    });
    runner.register("waits", waits).unwrap();
    runner.start().await.unwrap();

    let id = runner.enqueue("commits", EnqueueOptions::default()).await;
    let id = id.unwrap().id;
    soon("the commit", says.recv()).await.unwrap();
    let cancelling = runner.cancel(&id);
    tokio::pin!(cancelling);
    let ended = std::future::poll_fn(|cx| Poll::Ready(cancelling.as_mut().poll(cx).is_ready()));
    assert!(!ended.await, "cancelled while it commits");
    finish.notify_one();
    soon("the cancel", cancelling).await;
    assert_eq!(job(&runner, &id).await.state, State::Done);

    let id = runner.enqueue("waits", EnqueueOptions::default()).await;
    let id = id.unwrap().id;
    soon("the job", says.recv()).await.unwrap();
    soon("the cancel", runner.cancel(&id)).await;
    let cancelled = job(&runner, &id).await;
    assert_eq!(cancelled.state, State::Failed);
    assert_eq!(cancelled.last_error, "no commit: context canceled");
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handler_past_its_timeout_is_told_so() {
    let mut clock = step_clock().await;
    let runner = runner(&Memory::default(), clock.clock());
    let hang = handler(|ctx, _| async move { Err(ctx.done().await.to_string().into()) });
    let config = HandlerConfig {
        timeout: Duration::from_millis(1),
        ..HandlerConfig::default()
    };
    runner.register_with("hangs", hang, config).unwrap();
    runner.start().await.unwrap();
    let id = runner.enqueue("hangs", EnqueueOptions::default()).await;
    clock.settled().await;
    let failed = job(&runner, &id.unwrap().id).await;
    assert_eq!(
        failed.last_error,
        "jobs: hangs handler ran past its 1ms timeout: context deadline exceeded"
    );
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn done_jobs_are_trimmed_after_their_retention_and_dead_ones_kept() {
    let mut clock = step_clock().await;
    let (log, mut lines) = mpsc::unbounded_channel();
    let runner = Runner::new(Options {
        store: Some(Arc::new(Memory::default())),
        data_dir: "/nonexistent".into(),
        build: String::new(),
        log: Arc::new(move |line| drop(log.send(line))),
        clock: clock.clock(),
    });
    runner.register("ok", nothing()).unwrap();
    runner.register("bad", failing("boom")).unwrap();
    runner.start().await.unwrap();
    clock.armed("jobs-trim").await;
    let once = EnqueueOptions {
        max_attempts: 1,
        ..EnqueueOptions::default()
    };
    let old = runner.enqueue("ok", once.clone()).await.unwrap().id;
    let dead = runner.enqueue("bad", once.clone()).await.unwrap().id;
    clock.settled().await;
    clock.advance(2 * TRIM_INTERVAL).await;
    let new = runner.enqueue("ok", once).await.unwrap().id;
    clock.settled().await;
    for by in [RETENTION - 2 * TRIM_INTERVAL, TRIM_INTERVAL] {
        clock.armed("jobs-trim").await;
        clock.advance(by).await;
    }
    let trimmed = async { while !lines.recv().await.unwrap().contains("trimmed 1 ") {} };
    soon("the trim", trimmed).await;
    assert!(runner.get(&old).await.unwrap().is_none());
    assert_eq!(job(&runner, &new).await.state, State::Done);
    assert_eq!(job(&runner, &dead).await.state, State::Dead);
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_counts_the_job_whose_panic_stopped_the_daemon_and_queues_the_others() {
    let mut clock = step_clock().await;
    let store = Memory::default();
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_str().unwrap();
    let before = runner(&store, Clock::default());
    before.register("work", nothing()).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let queued = before.enqueue("work", EnqueueOptions::default()).await;
        let id = queued.unwrap().id;
        store.change(&id, |job| {
            job.state = State::Running;
            job.attempts = 1;
        });
        ids.push(id);
    }
    let record = dir.path().join(panics::RECORD);
    let panicked = format!(
        r#"{{"job":"{}","error":"jobs: handler panic: oh"}}"#,
        ids[0]
    );
    let panicked_again = panicked.clone();
    fs::write(&record, panicked).unwrap();

    let after = runner_in(&store, clock.clock(), data_dir);
    after.register("work", nothing()).unwrap();
    after.start().await.unwrap();
    clock.settled().await;
    let panicked = job(&after, &ids[0]).await;
    assert_eq!((panicked.state, panicked.attempts), (State::Failed, 1));
    assert_eq!(panicked.last_error, "jobs: handler panic: oh");
    assert_eq!(job(&after, &ids[1]).await.state, State::Done);
    assert!(!record.exists());
    after.stop().await;

    fs::write(&record, panicked_again).unwrap();
    let stopped_before_it_forgot = runner_in(&store, clock.clock(), data_dir);
    stopped_before_it_forgot
        .register("work", nothing())
        .unwrap();
    stopped_before_it_forgot.start().await.unwrap();
    clock.settled().await;
    let panicked = job(&stopped_before_it_forgot, &ids[0]).await;
    assert_eq!((panicked.state, panicked.attempts), (State::Failed, 1));
    stopped_before_it_forgot.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_tells_of_the_job_whose_panic_used_its_last_attempt() {
    let mut clock = step_clock().await;
    let store = Memory::default();
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join(panics::RECORD);
    let runner = runner_in(&store, clock.clock(), dir.path().to_str().unwrap());
    runner.register("work", nothing()).unwrap();
    let options = EnqueueOptions {
        max_attempts: 1,
        ..EnqueueOptions::default()
    };
    let id = runner.enqueue("work", options).await.unwrap().id;
    store.change(&id, |job| (job.state, job.attempts) = (State::Running, 1));
    fs::write(&record, format!(r#"{{"job":"{id}","error":"oh"}}"#)).unwrap();
    let (told, mut dead) = mpsc::unbounded_channel();
    runner.on_terminal_failure(Arc::new(move |job| {
        told.send((job.id, job.last_error)).unwrap();
        Box::pin(std::future::ready(()))
    }));
    runner.start().await.unwrap();
    clock.settled().await;
    assert_eq!(job(&runner, &id).await.state, State::Dead);
    assert_eq!(dead.try_recv().unwrap(), (id, "oh".into()));
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_removes_a_record_of_a_panic_that_cannot_be_read() {
    let mut clock = step_clock().await;
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join(panics::RECORD);
    fs::write(&record, "half a rec").unwrap();
    let data_dir = dir.path().to_str().unwrap();
    let runner = runner_in(&Memory::default(), clock.clock(), data_dir);
    runner.start().await.unwrap();
    clock.settled().await;
    assert!(!record.exists());
    runner.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_follows_a_job_hears_of_its_first_run_or_that_the_queue_stopped() {
    let mut clock = step_clock().await;
    let store = Memory::default();
    let runner = runner(&store, clock.clock());
    runner.register("good", nothing()).unwrap();
    runner.register("bad", failing("boom")).unwrap();
    runner.start().await.unwrap();
    clock.settled().await;
    let now = clock.clock().now();
    let save = |kind: &str, delay| {
        let job = NewJob::new(kind, named("", 0, delay));
        let followed = runner.follow(&job.id);
        let job = job.over(None, now);
        store.0.lock().jobs.insert(job.id.clone(), job);
        runner.wake();
        followed
    };
    for (kind, state) in [
        ("good", State::Done),
        ("bad", State::Failed),
        ("unknown", State::Dead),
    ] {
        let ended = soon("its first run", save(kind, Duration::ZERO).ended()).await;
        assert_eq!(ended.unwrap().state, state, "{kind}");
    }
    let waiting = save("good", HOUR);
    runner.stop().await;
    assert!(soon("the stop", waiting.ended()).await.is_none());
    let late = save("good", Duration::ZERO);
    assert!(soon("no queue", late.ended()).await.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_ends_while_a_running_job_follows_one_that_will_not_start() {
    let mut clock = step_clock().await;
    let store = Memory::default();
    let runner = runner(&store, clock.clock());
    runner.register("followed", nothing()).unwrap();
    let (asked, mut asks) = mpsc::unbounded_channel();
    let queue = runner.clone();
    let follower = handler(move |_, _| {
        let (queue, asked) = (queue.clone(), asked.clone());
        async move {
            let waiting = queue.enqueue("followed", named("", 0, HOUR)).await;
            let followed = queue.follow(&waiting.unwrap().id);
            asked.send(()).unwrap();
            Ok(followed.ended().await.is_some().to_string())
        }
    });
    runner.register("follower", follower).unwrap();
    runner.start().await.unwrap();
    let follower = runner.enqueue("follower", EnqueueOptions::default()).await;
    soon("the follower", asks.recv()).await.unwrap();
    soon("the stop", runner.stop()).await;
    let ended = store.0.lock().jobs[&follower.unwrap().id].clone();
    assert_eq!((ended.state, &ended.result[..]), (State::Done, "false"));
    clock.settled().await;
}

/// A start of the daemon that is stopped while the job runs: the store is copied then, as a kill leaves it.
async fn stopped_while_it_runs(store: &Memory, clock: Clock, data_dir: &str) -> Memory {
    let runner = runner_in(store, clock, data_dir);
    let (copied, mut copies) = mpsc::unbounded_channel();
    let running = store.clone();
    let work = handler(move |_, _| {
        let kept = Kept {
            jobs: running.0.lock().jobs.clone(),
            ..Kept::default()
        };
        copied.send(Memory(Arc::new(Mutex::new(kept)))).unwrap();
        async { Ok(String::new()) }
    });
    runner.register("work", work).unwrap();
    runner.start().await.unwrap();
    let left = soon("the job", copies.recv()).await.unwrap();
    runner.stop().await;
    left
}

#[tokio::test(flavor = "multi_thread")]
async fn a_healthy_job_keeps_its_attempts_over_more_restarts_than_its_limit() {
    let mut clock = step_clock().await;
    let mut store = Memory::default();
    let before = runner(&store, Clock::default());
    before.register("work", nothing()).unwrap();
    let queued = before.enqueue("work", EnqueueOptions::default()).await;
    let id = queued.unwrap().id;
    store.change(&id, |job| (job.state, job.attempts) = (State::Running, 1));
    for _ in 0..7 {
        store = stopped_while_it_runs(&store, clock.clock(), "/nonexistent").await;
    }

    let after = runner(&store, clock.clock());
    after.register("work", failing("boom")).unwrap();
    after.start().await.unwrap();
    clock.settled().await;
    let failed = job(&after, &id).await;
    assert_eq!((failed.state, failed.attempts), (State::Failed, 1));
    after.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_asked_for_again_before_a_stop_starts_over() {
    let mut clock = step_clock().await;
    let store = Memory::default();
    let before = runner(&store, Clock::default());
    before.register("work", nothing()).unwrap();
    let queued = before.enqueue("work", EnqueueOptions::default()).await;
    let id = queued.unwrap().id;
    store.change(&id, |job| {
        (job.state, job.attempts, job.requeued) = (State::Running, 4, true);
    });
    let after = runner(&store, clock.clock());
    after.register("work", failing("boom")).unwrap();
    after.start().await.unwrap();
    clock.settled().await;
    let failed = job(&after, &id).await;
    assert_eq!((failed.state, failed.attempts), (State::Failed, 1));
    after.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_says_not_now_is_tried_a_minute_later_and_keeps_its_attempts() {
    let mut clock = step_clock().await;
    let runner = runner(&Memory::default(), clock.clock());
    let away = Arc::new(AtomicUsize::new(7));
    let left = away.clone();
    let visit = handler(move |_, _| {
        let away = left.load(Ordering::Relaxed) > 0;
        if away {
            left.fetch_sub(1, Ordering::Relaxed);
        }
        async move {
            match away {
                true => Err(Failure::not_now("the home is away")),
                false => Err("boom".into()),
            }
        }
    });
    runner.register("visit", visit).unwrap();
    runner.start().await.unwrap();
    let queued = runner.enqueue("visit", EnqueueOptions::default()).await;
    let id = queued.unwrap().id;
    for _ in 0..7 {
        clock.settled().await;
        let waiting = job(&runner, &id).await;
        assert_eq!((waiting.state, waiting.attempts), (State::Queued, 0));
        assert_eq!(waiting.last_error, "the home is away");
        assert_eq!(waiting.scheduled_at, clock.clock().now() + MINUTE);
        clock.armed("jobs-poll").await;
        clock.advance(MINUTE).await;
    }
    clock.settled().await;
    let failed = job(&runner, &id).await;
    assert_eq!((failed.state, failed.attempts), (State::Failed, 1));
    runner.stop().await;
}

/// Stops the process on a panic, as the daemon does, without a core dump for the machine to report.
fn install_panics(dir: &str) {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0);
    }
    panics::install(dir.as_ref(), |_| false);
}

/// The handler panics before it returns its future. The panic stops the process, so that is a process of its own.
#[test]
fn a_panic_anywhere_in_a_handler_is_written_down_as_that_jobs() {
    const CHILD: &str = "JOBS_CHILD";
    if let Ok(dir) = std::env::var(CHILD) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            install_panics(&dir);
            let runner = runner_in(&Memory::default(), Clock::default(), &dir);
            let panics =
                |_, job: Job| -> BoxFuture<Result<String, Failure>> { panic!("{}", job.id) };
            runner.register("panics", Arc::new(panics)).unwrap();
            runner.start().await.unwrap();
            let queued = runner.enqueue("panics", EnqueueOptions::default()).await;
            queued.unwrap();
            std::future::pending::<()>().await;
        });
    }
    let dir = tempfile::tempdir().unwrap();
    let name = "a_panic_anywhere_in_a_handler_is_written_down_as_that_jobs";
    let child = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture"])
        .env(CHILD, dir.path())
        .output()
        .unwrap();
    assert!(!child.status.success());
    let read = here(|fs| panics::read(fs, dir.path())).unwrap().unwrap();
    assert_eq!(read.error, format!("jobs: handler panic: {}", read.job));
}

/// Keeps the two cron entries of the test below in a file, for the daemon's next start.
fn save_entries(store: &Memory, path: &Path) {
    let kept = store.0.lock();
    let lines = kept.jobs.values().map(|job| {
        let Job { id, kind, .. } = job;
        let due = job.scheduled_at.duration_since(SystemTime::UNIX_EPOCH);
        format!(
            "{id} {kind} {} {}\n",
            job.state.as_str(),
            due.unwrap().as_secs()
        )
    });
    let staged = path.with_extension("new");
    fs::write(&staged, lines.collect::<String>()).unwrap();
    fs::rename(&staged, path).unwrap();
}

fn load_entries(path: &Path) -> Memory {
    let store = Memory::default();
    for line in fs::read_to_string(path).unwrap_or_default().lines() {
        let [id, kind, state, due] = line.split(' ').collect::<Vec<_>>()[..] else {
            panic!("{line}");
        };
        let due = SystemTime::UNIX_EPOCH + Duration::from_secs(due.parse().unwrap());
        let entry = Job {
            id: id.into(),
            kind: kind.into(),
            unique_key: "cron".into(),
            priority: 0,
            payload: String::new(),
            result: String::new(),
            state: State::parse(state).unwrap(),
            attempts: 0,
            max_attempts: 0,
            scheduled_at: due,
            last_error: String::new(),
            last_diagnostic: String::new(),
            created_at: due,
            updated_at: due,
            requeued: false,
            commit_guard: Arc::default(),
        };
        store.0.lock().jobs.insert(id.into(), entry);
    }
    store
}

/// One life of a daemon with two cron kinds. The one called bad panics, fails or works; then it is stopped.
async fn live(dir: &str, build: &str, bad: String) {
    let mut clock = step_clock().await;
    let entries = Path::new(dir).join("entries");
    let store = load_entries(&entries);
    let runner = Runner::new(Options {
        store: Some(Arc::new(store.clone())),
        data_dir: dir.into(),
        build: build.into(),
        log: Arc::new(|line| println!("{line}")),
        clock: clock.clock(),
    });
    let running = store.clone();
    let run_bad = handler(move |_, _| {
        save_entries(&running, &entries);
        let bad = bad.clone();
        async move {
            match bad.as_str() {
                "panics" => panic!("oh"),
                "fails" => Err("no".to_string().into()),
                _ => Ok(String::new()),
            }
        }
    });
    let config = HandlerConfig::default();
    runner
        .register_cron("bad", MINUTE, run_bad, config)
        .unwrap();
    let good = handler(|_, _| async {
        println!("the good cron ran");
        Ok(String::new())
    });
    runner.register_cron("good", HOUR, good, config).unwrap();
    runner.start().await.unwrap();
    let now = EnqueueOptions {
        unique_key: "cron".into(),
        run_now: true,
        ..EnqueueOptions::default()
    };
    if let Err(err) = runner.enqueue("bad", now).await {
        println!("run now: {err}");
    }
    clock.advance(MINUTE).await;
    clock.settled().await;
    if let Err(err) = runner.cron_entry("bad").await {
        println!("entry: {err}");
    }
    clock.advance(HOUR).await;
    clock.settled().await;
    runner.stop().await;
    save_entries(&store, &Path::new(dir).join("entries"));
}

#[test]
fn a_cron_kind_that_stops_the_daemon_five_times_without_a_good_run_is_left_off() {
    const CHILD: &str = "CRON_CHILD";
    let child = |name| std::env::var(format!("{CHILD}_{name}"));
    if let Ok(dir) = child("DIR") {
        install_panics(&dir);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (build, bad) = (child("BUILD").unwrap(), child("BAD").unwrap());
        return runtime.block_on(live(&dir, &build, bad));
    }
    let dir = tempfile::tempdir().unwrap();
    let start = |build: &str, bad: &str| {
        let name = "a_cron_kind_that_stops_the_daemon_five_times_without_a_good_run_is_left_off";
        let ended = Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--nocapture"])
            .env(format!("{CHILD}_DIR"), dir.path())
            .env(format!("{CHILD}_BUILD"), build)
            .env(format!("{CHILD}_BAD"), bad)
            .output()
            .unwrap();
        let said = String::from_utf8(ended.stdout).unwrap();
        (ended.status.success(), said)
    };
    let stops = |build: &str, times: usize| {
        for time in 1..=times {
            let (survived, said) = start(build, "panics");
            assert!(!survived, "build {build}, panic {time}: {said}");
        }
    };
    let runs = |build: &str, bad: &str| {
        let (survived, said) = start(build, bad);
        assert!(survived && !said.contains("LEFT OFF"), "{said}");
    };

    let left_off = |build: &str| {
        let (survived, said) = start(build, "panics");
        assert!(survived, "{said}");
        assert!(said.contains("the good cron ran"), "{said}");
        let why = "it stopped the daemon 5 times without a good run between, last: jobs: handler panic: oh; another build of attn tries it again";
        for line in [
            format!("jobs: CRON bad IS LEFT OFF: {why}"),
            format!("run now: jobs: cron entry for bad is not armed: {why}"),
            format!("entry: jobs: cron entry for bad is not armed: {why}"),
        ] {
            assert!(said.contains(&line), "{said}");
        }
    };

    stops("one", 4);
    runs("one", "works");
    stops("one", 4);
    runs("one", "fails");
    stops("one", 1);
    left_off("one");
    left_off("one");
    stops("two", 4);
    stops("three", 5);
    left_off("three");
    runs("one", "works");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_runner_starts_once_alone_and_a_start_during_its_stop_is_refused() {
    let clock = step_clock().await;
    let store = Memory::default();
    let first = runner(&store, clock.clock());
    let (started, starts) = oneshot::channel();
    let started = Mutex::new(Some(started));
    let finish = Arc::new(Notify::new());
    let gate = finish.clone();
    let slow = handler(move |_, _| {
        let (started, gate) = (started.lock().take().unwrap(), gate.clone());
        async move {
            started.send(()).unwrap();
            gate.notified().await;
            Ok(String::new())
        }
    });
    first.register("slow", slow).unwrap();
    first.start().await.unwrap();
    first.start().await.unwrap_err();
    let second = runner(&store, clock.clock());
    assert_eq!(second.start().await, Err("held".into()));
    let queued = first.enqueue("slow", EnqueueOptions::default()).await;
    queued.unwrap();
    soon("the job", starts).await.unwrap();
    let stopping = first.clone();
    let stopping = tokio::spawn(async move { stopping.stop().await });
    while store.0.lock().locked && !stopping.is_finished() {
        assert!(first.start().await.is_err());
        finish.notify_one();
    }
    soon("the stop", stopping).await.unwrap();
    let third = runner(&store, clock.clock());
    third.start().await.unwrap();
    third.stop().await;

    let none = Runner::new(Options {
        store: None,
        data_dir: String::new(),
        build: String::new(),
        log: Arc::new(|_| {}),
        clock: clock.clock(),
    });
    assert_eq!(none.register("x", nothing()), Err(Error::Disabled));
    none.start().await.unwrap();
    none.stop().await;
}

#[test]
fn a_folder_has_one_runner_lock_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("made").to_str().unwrap().to_string();
    let lock = || here(|fs| DirLock::acquire(fs, &dir, Arc::new(|_| {})));
    let held = lock().unwrap();
    let path = held.path().to_string();
    let refused = lock().err().unwrap();
    let pid = std::process::id();
    assert_eq!(
        refused,
        format!(
            "acquire runner lock {path}: jobs: another runner already owns this store (held by pid {pid})"
        )
    );
    drop(held);
    lock().unwrap();
}
