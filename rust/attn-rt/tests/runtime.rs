#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use attn_rt::{
    Answered, CancelCtx, ClientQueue, Clock, CtxError, Database, KeyedLocks, KeyedOrder, Lifetime,
    Offer, files, process, snapshots::Snapshots,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn stop_waits_for_admitted_work_and_admits_no_more() {
    let life = Lifetime::new();
    let (finish, finished) = oneshot::channel::<()>();
    let ran = Arc::new(AtomicUsize::new(0));
    let counted = ran.clone();
    assert!(life.go("save", async move {
        let _ = finished.await;
        counted.fetch_add(1, Ordering::SeqCst);
    }));
    life.end();
    assert!(!life.go("late", async {}));
    assert!(life.done().is_cancelled());
    assert_eq!(life.stragglers(), "save x1");
    let waiting = life.clone();
    let stop = tokio::spawn(async move { waiting.wait(|_| {}).await });
    tokio::task::yield_now().await;
    assert!(!stop.is_finished());
    finish.send(()).unwrap();
    stop.await.unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_context_ends_with_the_first_cause_and_hands_it_to_its_children() {
    let (parent, _keep) = CancelCtx::background().with_cancel();
    let (limited, _limit) = parent.with_timeout(Duration::from_secs(5));
    let (child, _child) = limited.with_timeout(Duration::from_secs(60));
    assert_eq!(child.err(), None);
    assert_eq!(child.done().await, CtxError::DeadlineExceeded);
    assert_eq!(parent.err(), None);
    parent.cancel_cause(CtxError::Cause("the app left".into()));
    assert_eq!(child.err(), Some(CtxError::DeadlineExceeded));
    assert_eq!(parent.err(), Some(CtxError::Cause("the app left".into())));
    let (dropped, guard) = CancelCtx::background().with_cancel();
    drop(guard);
    assert_eq!(dropped.done().await, CtxError::Canceled);
}

#[tokio::test(start_paused = true)]
async fn a_full_stream_lane_leaves_the_control_lane_open() {
    let (queue, mut outbox) = ClientQueue::new(2, 2, 1);
    assert!(queue.send_stream("s1", Duration::from_secs(1)).await);
    assert!(queue.send_stream("s2", Duration::from_secs(1)).await);
    assert!(!queue.send_stream("s3", Duration::from_secs(1)).await);
    assert_eq!(queue.offer("c1"), Offer::Queued);
    assert_eq!(queue.offer("c2"), Offer::Queued);
    assert_eq!(queue.offer("c3"), Offer::Full);
    assert_eq!(outbox.recv().await, Some("s1"));
    assert!(queue.send_stream("s4", Duration::from_secs(1)).await);
    assert!(queue.close());
    assert_eq!(queue.offer("late"), Offer::Closed);
    let mut rest = Vec::new();
    while let Some(message) = outbox.recv().await {
        rest.push(message);
    }
    assert_eq!(rest, ["s2", "c1", "c2", "s4"]);
}

#[tokio::test]
async fn a_command_waiting_for_room_leaves_the_freed_slots_to_answers() {
    let (queue, mut outbox) = ClientQueue::new(1, 4, 2);
    let queue = Arc::new(queue);
    for n in 0..4 {
        assert_eq!(queue.offer(n), Offer::Queued);
    }
    let waiting = queue.clone();
    let pump =
        tokio::spawn(async move { waiting.await_control_room(&CancellationToken::new()).await });
    tokio::task::yield_now().await;
    outbox.recv().await;
    assert_eq!(queue.offer(4), Offer::Queued);
    outbox.recv().await;
    tokio::task::yield_now().await;
    assert!(!pump.is_finished());
    outbox.recv().await;
    pump.await.unwrap();
}

#[tokio::test]
async fn a_client_that_left_ends_the_wait_for_room() {
    let (queue, _outbox) = ClientQueue::new(1, 2, 0);
    assert_eq!(queue.offer(()), Offer::Queued);
    let gone = CancellationToken::new();
    gone.cancel();
    queue.await_control_room(&gone).await;
}

#[tokio::test]
async fn a_keyed_lock_excludes_and_forgets_its_key_even_when_a_waiter_is_dropped() {
    let locks = KeyedLocks::default();
    let held = locks.lock("s1").await;
    let _other = locks.lock("s2").await;
    {
        let waiter = locks.lock("s1");
        tokio::pin!(waiter);
        assert!(
            tokio::time::timeout(Duration::from_millis(1), waiter.as_mut())
                .await
                .is_err()
        );
        assert_eq!(locks.len(), 2);
    }
    drop(held);
    assert_eq!(locks.len(), 1);
    drop(locks.lock("s1").await);
}

#[tokio::test]
async fn commands_under_one_key_run_in_the_order_they_came() {
    let order = KeyedOrder::default();
    let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let (open, opened) = oneshot::channel::<()>();
    let first = seen.clone();
    let runner = order.queue(
        &"t",
        Box::pin(async move {
            let _ = opened.await;
            first.lock().push(1);
        }),
    );
    let running = tokio::spawn(runner.unwrap().run());
    tokio::task::yield_now().await;
    let second = seen.clone();
    assert!(
        order
            .queue_behind_running(&"t", Box::pin(async move { second.lock().push(2) }))
            .is_none()
    );
    assert!(
        order
            .queue_behind_running(&"other", Box::pin(async {}))
            .is_some()
    );
    open.send(()).unwrap();
    running.await.unwrap();
    assert_eq!(*seen.lock(), [1, 2]);
    assert!(
        order
            .queue_behind_running(&"t", Box::pin(async {}))
            .is_some()
    );
}

#[tokio::test]
async fn a_command_waits_for_the_answer_of_a_send_that_has_started() {
    let order = KeyedOrder::default();
    let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let (sent, unanswered) = oneshot::channel();
    let send = Box::new(move |answered: Answered<&'static str>| {
        assert!(sent.send(answered).is_ok());
        Box::pin(async {}) as attn_rt::BoxFuture<()>
    });
    order.send(&"t", send).unwrap().run().await;
    let answered = unanswered.await.unwrap();
    let does = |what: &'static str| {
        let seen = seen.clone();
        Box::pin(async move { seen.lock().push(what) })
    };
    let mut command = order.queue_behind_running(&"t", does("command")).unwrap();
    assert!(is_pending(command.as_mut()).await);
    assert!(order.queue(&"t", does("later")).is_none());
    assert!(seen.lock().is_empty());
    drop(answered);
    command.await;
    assert_eq!(*seen.lock(), ["command", "later"]);
}

#[tokio::test]
async fn a_queued_write_commits_after_its_caller_left_and_an_error_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        files::here(|fs| Database::open(fs, &dir.path().join("t.db"), 2, |_| Ok(false))).unwrap(),
    );
    db.write(|tx| Ok::<_, attn_rt::db::DbError>(tx.execute_batch("CREATE TABLE t (n INTEGER)")?))
        .await
        .unwrap();
    let refused: Result<(), attn_rt::db::DbError> = db
        .write(|tx| {
            tx.execute("INSERT INTO t VALUES (1)", [])?;
            Err(attn_rt::db::DbError::Closed)
        })
        .await;
    assert!(refused.is_err());
    let (started, starting) = std::sync::mpsc::channel();
    let (open, opened) = std::sync::mpsc::channel::<()>();
    let abandoned = db.clone();
    let caller = tokio::spawn(async move {
        abandoned
            .write(move |tx| {
                started.send(()).unwrap();
                opened.recv().unwrap();
                Ok::<_, attn_rt::db::DbError>(tx.execute("INSERT INTO t VALUES (2)", [])?)
            })
            .await
    });
    tokio::task::spawn_blocking(move || starting.recv().unwrap())
        .await
        .unwrap();
    caller.abort();
    let _ = caller.await;
    open.send(()).unwrap();
    db.close().await;
    assert!(
        db.read(|_| Ok::<_, attn_rt::db::DbError>(()))
            .await
            .is_err()
    );
    let after = rusqlite::Connection::open(dir.path().join("t.db")).unwrap();
    let rows: Vec<i64> = after
        .prepare("SELECT n FROM t")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows, [2]);
}

#[tokio::test(start_paused = true)]
async fn a_deadline_that_passed_before_the_parent_ended_is_the_cause_even_when_read_later() {
    let (parent, _keep) = CancelCtx::background().with_cancel();
    let (early, _early) = parent.with_timeout(Duration::from_secs(5));
    let (late, _late) = parent.with_timeout(Duration::from_secs(60));
    let below_early = early.with_cancel();
    tokio::time::advance(Duration::from_secs(6)).await;
    parent.cancel_cause(CtxError::Cause("the app left".into()));
    tokio::time::advance(Duration::from_secs(60)).await;
    assert_eq!(below_early.0.err(), Some(CtxError::DeadlineExceeded));
    assert_eq!(early.err(), Some(CtxError::DeadlineExceeded));
    assert_eq!(late.err(), Some(CtxError::Cause("the app left".into())));
}

#[tokio::test(start_paused = true)]
async fn a_context_made_under_an_ended_parent_ends_with_the_parents_cause() {
    let (parent, _keep) = CancelCtx::background().with_cancel();
    parent.cancel_cause(CtxError::Cause("the app left".into()));
    let (child, _child) = parent.with_timeout(Duration::ZERO);
    assert_eq!(child.err(), Some(CtxError::Cause("the app left".into())));
}

struct AsksWhenWoken(Lifetime, std::sync::Mutex<Option<bool>>);

impl std::task::Wake for AsksWhenWoken {
    fn wake(self: Arc<Self>) {
        *self.1.lock().unwrap() = Some(self.0.ended());
    }
}

#[tokio::test]
async fn whoever_the_end_wakes_can_ask_the_lifetime_at_once() {
    let life = Lifetime::new();
    let asks = Arc::new(AsksWhenWoken(life.clone(), std::sync::Mutex::new(None)));
    let mut waits = Box::pin(life.done().cancelled());
    let waker = std::task::Waker::from(asks.clone());
    assert!(
        waits
            .as_mut()
            .poll(&mut std::task::Context::from_waker(&waker))
            .is_pending()
    );
    life.end();
    assert_eq!(*asks.1.lock().unwrap(), Some(true));
}

#[tokio::test]
async fn work_the_lifetime_refuses_comes_back_unstarted() {
    let life = Lifetime::new();
    let (ran, mut runs) = tokio::sync::mpsc::unbounded_channel();
    let started = ran.clone();
    assert!(
        life.go_or_hand_back("admitted", async move { started.send("admitted").unwrap() })
            .is_ok()
    );
    assert_eq!(runs.recv().await, Some("admitted"));
    life.end();
    let Err(refused) = life.go_or_hand_back("late", async move { ran.send("late").unwrap() })
    else {
        panic!("admitted after the end")
    };
    life.wait(|_| {}).await;
    assert!(runs.try_recv().is_err());
    refused.await;
    assert_eq!(runs.recv().await, Some("late"));
}

#[tokio::test]
async fn a_thread_outside_the_runtime_starts_tasks_and_timers() {
    let life = Lifetime::new();
    let (ran, mut runs) = tokio::sync::mpsc::unbounded_channel();
    let owner = life.clone();
    let database = std::thread::spawn(move || {
        let timer = ran.clone();
        assert!(owner.go("task", async move { ran.send("task").unwrap() }));
        owner
            .after_func(&Clock::default(), "timer", Duration::ZERO, move || {
                Box::pin(async move { timer.send("timer").unwrap() })
            })
            .detach();
    });
    let mut seen = [runs.recv().await.unwrap(), runs.recv().await.unwrap()];
    seen.sort_unstable();
    assert_eq!(seen, ["task", "timer"]);
    database.join().unwrap();
    life.end();
    life.wait(|_| {}).await;
}

#[tokio::test]
async fn a_timer_set_after_the_stop_starts_no_task() {
    let life = Lifetime::new();
    life.end();
    life.wait(|_| {}).await;
    life.after_func(&Clock::default(), "late", Duration::ZERO, || {
        Box::pin(async { panic!("ran after the stop") })
    })
    .detach();
    assert_eq!(
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks(),
        0
    );
}

#[tokio::test(start_paused = true)]
async fn a_function_timer_runs_when_detached_and_not_when_stopped_or_dropped() {
    let life = Lifetime::new();
    let (ran, mut runs) = tokio::sync::mpsc::unbounded_channel();
    let after = |name: &'static str| {
        let ran = ran.clone();
        life.after_func(&Clock::default(), name, Duration::from_secs(1), move || {
            Box::pin(async move { ran.send(name).unwrap() })
        })
    };
    after("detached").detach();
    drop(after("dropped"));
    let kept = after("kept");
    assert!(after("stopped").stop());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!kept.stop());
    life.end();
    life.wait(|_| {}).await;
    let mut seen = Vec::new();
    while let Ok(name) = runs.try_recv() {
        seen.push(name);
    }
    seen.sort_unstable();
    assert_eq!(seen, ["detached", "kept"]);
}

#[tokio::test(start_paused = true)]
async fn stopping_an_elapsed_timer_nobody_read_takes_its_firing_back() {
    let mut timer = Clock::default().new_timer("retry", Duration::from_secs(1));
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(timer.stop());
    assert!(!timer.stop());
    assert!(is_pending(timer.fired()).await);
    assert!(!timer.reset(Duration::from_secs(1)));
    timer.fired().await;
    assert!(!timer.stop());
}

async fn is_pending<T>(waits: impl Future<Output = T>) -> bool {
    tokio::select! {
        biased;
        _ = waits => false,
        () = std::future::ready(()) => true,
    }
}

type Seen = Arc<parking_lot::Mutex<Vec<&'static str>>>;
type Held = Arc<parking_lot::Mutex<Vec<Answered<&'static str>>>>;

fn send_holding_its_answer(
    seen: &Seen,
    held: &Held,
    name: &'static str,
) -> attn_rt::keyed::Send<&'static str> {
    let (seen, held) = (seen.clone(), held.clone());
    Box::new(move |answered| {
        Box::pin(async move {
            seen.lock().push(name);
            held.lock().push(answered);
        })
    })
}

fn command(seen: &Seen, name: &'static str) -> attn_rt::BoxFuture<()> {
    let seen = seen.clone();
    Box::pin(async move { seen.lock().push(name) })
}

#[tokio::test]
async fn sends_under_one_key_go_out_without_waiting_for_answers_and_a_command_waits_for_every_answer_before_it()
 {
    let order = KeyedOrder::default();
    let (seen, held) = (Seen::default(), Held::default());
    let runner = order
        .send(&"t", send_holding_its_answer(&seen, &held, "sent 1"))
        .unwrap();
    assert!(
        order
            .send(&"t", send_holding_its_answer(&seen, &held, "sent 2"))
            .is_none()
    );
    assert!(order.queue(&"t", command(&seen, "ran")).is_none());
    assert!(
        order
            .send(&"t", send_holding_its_answer(&seen, &held, "sent 3"))
            .is_none()
    );
    let mut run = Box::pin(runner.run());
    assert!(is_pending(&mut run).await);
    assert_eq!(*seen.lock(), ["sent 1", "sent 2"]);
    drop(held.lock().pop());
    assert!(
        is_pending(&mut run).await,
        "ran with the first send unanswered"
    );
    drop(held.lock().pop());
    run.await;
    assert_eq!(*seen.lock(), ["sent 1", "sent 2", "ran", "sent 3"]);
}

#[tokio::test]
async fn a_command_after_its_key_ran_dry_still_waits_for_answers_and_other_keys_do_not() {
    let order = KeyedOrder::default();
    let (seen, held) = (Seen::default(), Held::default());
    order
        .send(&"t", send_holding_its_answer(&seen, &held, "sent"))
        .unwrap()
        .run()
        .await;
    let mut later = Box::pin(order.queue(&"t", command(&seen, "ran")).unwrap().run());
    assert!(is_pending(&mut later).await, "ran with the send unanswered");
    order
        .queue(&"other", command(&seen, "other key"))
        .unwrap()
        .run()
        .await;
    held.lock().clear();
    later.await;
    assert_eq!(*seen.lock(), ["sent", "other key", "ran"]);
}

#[tokio::test]
async fn every_command_waiting_for_room_goes_on_when_the_last_answer_is_sent() {
    let (queue, mut outbox) = ClientQueue::new(1, 2, 0);
    let queue = Arc::new(queue);
    assert_eq!(queue.offer(()), Offer::Queued);
    let waiting: Vec<_> = (0..3)
        .map(|_| {
            let queue = queue.clone();
            tokio::spawn(async move { queue.await_control_room(&CancellationToken::new()).await })
        })
        .collect();
    tokio::task::yield_now().await;
    outbox.recv().await;
    for waiter in waiting {
        waiter.await.unwrap();
    }
}

#[tokio::test]
async fn a_runner_dropped_during_a_command_leaves_its_key_usable() {
    let order = KeyedOrder::default();
    let runner = order.queue(&"t", Box::pin(std::future::pending())).unwrap();
    assert!(
        order
            .queue(
                &"t",
                Box::pin(async { panic!("ran after its runner was dropped") })
            )
            .is_none()
    );
    assert!(is_pending(runner.run()).await);
    let (ran, runs) = oneshot::channel();
    order
        .queue(&"t", Box::pin(async move { ran.send(()).unwrap() }))
        .unwrap()
        .run()
        .await;
    runs.await.unwrap();
}

#[tokio::test]
async fn a_runner_dropped_before_it_started_leaves_its_key_usable() {
    let order = KeyedOrder::default();
    drop(
        order
            .queue(
                &"t",
                Box::pin(async { panic!("ran after its runner was dropped") }),
            )
            .unwrap()
            .run(),
    );
    assert!(
        order.queue(&"t", Box::pin(async {})).is_some(),
        "the key is still taken"
    );
}

#[tokio::test]
async fn a_database_without_readers_reads_what_it_wrote() {
    let dir = tempfile::tempdir().unwrap();
    for (path, readers) in [
        (std::path::PathBuf::from(":memory:"), 2),
        (dir.path().join("t.db"), 0),
    ] {
        let db = files::here(|fs| Database::open(fs, &path, readers, |_| Ok(false))).unwrap();
        db.write(|tx| {
            Ok::<_, attn_rt::db::DbError>(
                tx.execute_batch("CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (7)")?,
            )
        })
        .await
        .unwrap();
        let read = db
            .read(|tx| {
                Ok::<_, attn_rt::db::DbError>(
                    tx.query_row("SELECT n FROM t", [], |row| row.get::<_, i64>(0))?,
                )
            })
            .await
            .unwrap();
        assert_eq!(read, 7, "{}", path.display());
        db.close().await;
    }
}

#[tokio::test]
async fn a_close_ends_while_a_writer_it_waited_for_is_not_polled() {
    let dir = tempfile::tempdir().unwrap();
    let db =
        files::here(|fs| Database::open(fs, &dir.path().join("t.db"), 1, |_| Ok(false))).unwrap();
    let (open, opened) = std::sync::mpsc::channel::<()>();
    let mut writing = Box::pin(db.write(move |tx| {
        opened.recv().unwrap();
        Ok::<_, attn_rt::db::DbError>(tx.execute_batch("CREATE TABLE t (n INTEGER)")?)
    }));
    assert!(is_pending(writing.as_mut()).await);
    open.send(()).unwrap();
    db.close().await;
    writing.await.unwrap();
}

#[tokio::test]
async fn every_close_waits_for_the_queued_write() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        files::here(|fs| Database::open(fs, &dir.path().join("t.db"), 1, |_| Ok(false))).unwrap(),
    );
    let (open, opened) = std::sync::mpsc::channel::<()>();
    let owner = db.clone();
    let mut writing = Box::pin(owner.write(move |_| {
        opened.recv().unwrap();
        Ok::<_, attn_rt::db::DbError>(())
    }));
    assert!(is_pending(writing.as_mut()).await);
    let closing: Vec<_> = (0..2)
        .map(|_| {
            let db = db.clone();
            tokio::spawn(async move { db.close().await })
        })
        .collect();
    for _ in 0..3 {
        tokio::task::spawn_blocking(|| {}).await.unwrap();
    }
    assert!(closing.iter().all(|close| !close.is_finished()));
    open.send(()).unwrap();
    writing.await.unwrap();
    for close in closing {
        close.await.unwrap();
    }
}

#[test]
fn a_duration_go_refuses_is_refused() {
    use attn_rt::golang::parse_duration;
    assert_eq!(
        parse_duration("1h2m3.5s"),
        Some(Duration::from_millis(3_723_500))
    );
    assert_eq!(parse_duration("0"), Some(Duration::ZERO));
    for refused in [
        "",
        "5",
        "s",
        "1e9s",
        &format!("{}h", "9".repeat(400)),
        "2562048h",
    ] {
        assert_eq!(parse_duration(refused), None, "{refused:?}");
    }
}

#[tokio::test]
async fn a_state_reaches_the_app_when_the_caller_that_asked_for_it_is_dropped() {
    let life = Lifetime::new();
    let snapshots = Snapshots::new(life.clone());
    let (sent, mut sends) = tokio::sync::mpsc::unbounded_channel();
    let (open, opened) = oneshot::channel::<()>();
    let first = sent.clone();
    let asking = snapshots.send("sessions", move || async move {
        let _ = opened.await;
        first.send("sessions").unwrap();
    });
    assert!(is_pending(asking).await);
    let second = sent.clone();
    snapshots
        .send("bindings", move || async move {
            second.send("bindings").unwrap();
        })
        .await;
    open.send(()).unwrap();
    assert_eq!(sends.recv().await, Some("sessions"));
    assert_eq!(sends.recv().await, Some("bindings"));
    life.end();
    life.wait(|_| {}).await;
}

#[tokio::test]
async fn work_dropped_midway_still_sends_what_it_asked_for() {
    let life = Lifetime::new();
    let snapshots = Snapshots::new(life.clone());
    let (sent, mut sends) = tokio::sync::mpsc::unbounded_channel();
    for key in ["during", "after"] {
        let sent = sent.clone();
        let ask = snapshots.send(key, move || async move { sent.send(key).unwrap() });
        if key == "during" {
            let work = snapshots.coalesce(async {
                ask.await;
                std::future::pending::<()>().await;
            });
            assert!(is_pending(work).await);
        } else {
            ask.await;
        }
        assert_eq!(sends.recv().await, Some(key));
    }
    life.end();
    life.wait(|_| {}).await;
}

#[tokio::test(start_paused = true)]
async fn a_process_that_starts_after_its_limit_is_killed() {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    let (gate, mut open) = std::io::pipe().unwrap();
    let (mut printed, output) = std::io::pipe().unwrap();
    let mut command = process::command("cat");
    command.stdin(std::process::Stdio::piped()).stdout(output);
    let waits_on = gate.as_raw_fd();
    unsafe {
        command.pre_exec(move || {
            let mut byte = 0u8;
            match libc::read(waits_on, (&raw mut byte).cast(), 1) {
                1 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    let limit = Duration::from_secs(45);
    let mut starting = Box::pin(process::spawn(limit, command));
    assert!(is_pending(starting.as_mut()).await);
    tokio::time::advance(limit).await;
    let refused = starting.await.unwrap_err();
    assert_eq!(refused.to_string(), "the process did not start within 45s");
    open.write_all(b"x").unwrap();
    let ended = tokio::task::spawn_blocking(move || printed.read_to_end(&mut Vec::new()));
    assert_eq!(ended.await.unwrap().unwrap(), 0);
}

#[tokio::test]
async fn a_row_may_name_one_that_is_gone_as_the_go_daemon_leaves_them() {
    let dir = tempfile::tempdir().unwrap();
    let db =
        files::here(|fs| Database::open(fs, &dir.path().join("t.db"), 1, |_| Ok(false))).unwrap();
    db.write(|tx| {
        Ok::<_, attn_rt::db::DbError>(tx.execute_batch(
            "CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE c (p INTEGER REFERENCES p(id)); INSERT INTO c VALUES (7);",
        )?)
    })
    .await
    .unwrap();
    db.close().await;
}

#[test]
fn files_outside_that_never_answer_hold_up_no_other_file() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    let (answer, never) = std::sync::mpsc::channel::<()>();
    let never = Arc::new(std::sync::Mutex::new(never));
    runtime.block_on(async {
        let (hanging, mut hangs) = tokio::sync::mpsc::unbounded_channel();
        let stuck: Vec<_> = (0..20)
            .map(|_| {
                let (hanging, never) = (hanging.clone(), never.clone());
                tokio::spawn(files::outside(move |_| {
                    hanging.send(()).unwrap();
                    never.lock().unwrap().recv().unwrap_err();
                }))
            })
            .collect();
        for _ in 0..20 {
            hangs.recv().await.unwrap();
        }
        assert_eq!(files::run(|_| "own").await, "own");
        assert_eq!(files::outside(|_| "other").await, "other");
        drop(answer);
        for one in stuck {
            one.await.unwrap();
        }
    });
}

#[tokio::test]
async fn a_look_that_never_answers_holds_up_no_other_look() {
    let (answer, never) = std::sync::mpsc::channel::<()>();
    let (hanging, hangs) = oneshot::channel();
    let stuck = tokio::spawn(files::glance(move |_| {
        hanging.send(()).unwrap();
        never.recv().unwrap_err();
    }));
    hangs.await.unwrap();
    assert_eq!(files::glance(|_| "first").await, "first");
    assert_eq!(files::glance(|_| "second").await, "second");
    drop(answer);
    stuck.await.unwrap();
    assert_eq!(files::glance(|_| "after").await, "after");
}

#[tokio::test]
async fn started_file_work_ends_when_nobody_waits_for_it() {
    let (told, done) = oneshot::channel();
    drop(files::start(move |_| told.send("done")));
    assert_eq!(done.await, Ok("done"));
}
