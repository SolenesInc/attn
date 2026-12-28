//! What a chat keeps of its agent's journal while steps fail, panic, or take the daemon with them.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, AgentWork, Assistant, Batch, Change, Chat, Data, End, FailureKind, Input, InputChange,
    Log, Mark, Outcome, TaskStep, User, is_storage_failure,
};
use attn_rt::CancelCtx;
use attn_rt::files::here;
use futures_util::future::BoxFuture;
use rusqlite::Connection;
use tempfile::TempDir;
use tokio::sync::{Notify, Semaphore};

const JOURNAL: &str = "host/agent";

/// As often in a row the kernel lets a crash cut a task off.
const RESTART_LIMIT: usize = 5;

fn opened(folder: &Path) -> Log {
    here(|fs| Log::open(fs, folder.to_str().unwrap(), Arc::new(|_| {}))).unwrap()
}

fn new_log() -> (TempDir, Log) {
    let folder = tempfile::tempdir().unwrap();
    let log = opened(folder.path());
    (folder, log)
}

/// The folder as a daemon that was killed leaves it.
fn killed(folder: &Path) -> TempDir {
    let left = tempfile::tempdir().unwrap();
    let sessions = left.path().join("chat-sessions");
    fs::create_dir(&sessions).unwrap();
    for file in fs::read_dir(folder.join("chat-sessions")).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), sessions.join(file.file_name())).unwrap();
    }
    left
}

struct Steps<F>(F);

impl<F, W> AgentWork for Steps<F>
where
    F: Fn(TaskStep) -> W + Send + Sync,
    W: Future<Output = Result<(), Error>> + Send + 'static,
{
    fn drain(self: Arc<Self>, step: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin((self.0)(step))
    }

    fn start(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing starts an agent") })
    }

    fn stop(self: Arc<Self>, _: String) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing stops an agent") })
    }
}

fn steps<W>(step: impl Fn(TaskStep) -> W + Send + Sync + 'static) -> Arc<dyn AgentWork>
where
    W: Future<Output = Result<(), Error>> + Send + 'static,
{
    Arc::new(Steps(step))
}

fn at(offset: i64) -> Mark {
    Mark {
        host: JOURNAL.into(),
        offset,
    }
}

fn says(text: &str, offset: i64) -> Batch {
    Batch {
        entries: vec![Change::Append {
            id: "answer".into(),
            text: text.into(),
        }],
        journal: Some(at(offset)),
        ..Batch::default()
    }
}

/// A chat whose agent answers, with a message that waits.
async fn answering(log: &Log, chat: &str) -> Chat {
    let chat = log.chat(chat);
    let add = |id: &str, data| {
        Change::Add(Add {
            id: id.into(),
            data,
        })
    };
    let waits = Input {
        id: "waits".into(),
        text: "and then?".into(),
        ..Input::default()
    };
    let began = Batch {
        entries: vec![
            add("user", Data::User(User::default())),
            add("answer", Data::Assistant(Assistant::default())),
        ],
        inputs: vec![InputChange::Take(Box::new(waits))],
        journal: Some(at(0)),
        ..Batch::default()
    };
    chat.commit(began).await.unwrap();
    chat
}

async fn said(chat: &Chat) -> String {
    match &*chat.entry("answer").await.unwrap().unwrap().data {
        Data::Assistant(said) => said.text.clone(),
        other => panic!("{other:?} is no answer"),
    }
}

async fn end_of(chat: &Chat) -> Option<End> {
    let ends = chat.every_end().await.unwrap().entries;
    ends.last().map(|entry| match &*entry.data {
        Data::End(end) => end.clone(),
        other => panic!("{other:?} is no end"),
    })
}

async fn has_failed(chat: &Chat, why: &str) {
    let end = end_of(chat).await.expect("the run goes on");
    assert_eq!(end.outcome, Outcome::FAILED);
    let failure = end.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::AttnFailed);
    assert!(failure.details.contains(why), "{}", failure.details);
    assert_eq!(chat.head().await.unwrap().journal_ended, JOURNAL);
    let stored = chat.stored().await.unwrap();
    assert_eq!(stored.len(), 1, "the message that waited is gone");
}

#[tokio::test]
async fn a_drain_goes_on_where_each_of_its_steps_stopped_reading() {
    let (_folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let reads = steps(async |step: TaskStep| {
        let from = step.from.offset;
        let next = (from < 20).then_some(from + 10);
        step.commit(says(&format!("{from} "), from + 10), next)
            .await?;
        Ok(())
    });
    chat.drain(at(0), reads).await.unwrap();
    assert_eq!(said(&chat).await, "0 10 20 ");
    assert_eq!(chat.head().await.unwrap().journal, at(30));
}

#[tokio::test]
async fn a_step_that_fails_ends_its_run_and_leaves_the_message_that_waits() {
    let (_folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let fails = steps(async |_| Err("the line says nothing".into()));
    let failed = chat.drain(at(0), fails).await.unwrap_err();
    assert_eq!(failed.to_string(), "the line says nothing");
    has_failed(&chat, "the line says nothing").await;
}

#[tokio::test]
async fn a_step_that_panics_ends_its_own_run_while_another_chat_is_in_a_step() {
    let (_folder, log) = new_log();
    let (c, d) = (answering(&log, "c").await, answering(&log, "d").await);
    let (began, goes_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let slow = steps({
        let (began, goes_on) = (began.clone(), goes_on.clone());
        move |step: TaskStep| {
            let (began, goes_on) = (began.clone(), goes_on.clone());
            async move {
                began.notify_one();
                goes_on.notified().await;
                step.commit(says("done", 10), None).await?;
                Ok(())
            }
        }
    });
    let slowly = tokio::spawn(async move { (d.drain(at(0), slow).await, d) });
    began.notified().await;

    let panics = steps(async |_| panic!("the mapper does not know the line"));
    c.drain(at(0), panics).await.unwrap_err();
    has_failed(&c, "the mapper does not know the line").await;

    goes_on.notify_one();
    let (drained, d) = slowly.await.unwrap();
    drained.unwrap();
    assert_eq!(said(&d).await, "done");
    assert!(end_of(&d).await.is_none());
}

#[tokio::test]
async fn a_step_that_takes_each_daemon_with_it_ends_its_run_and_not_that_of_a_chat_between_steps() {
    let (mut folder, mut log) = new_log();
    answering(&log, "c").await;
    let d = answering(&log, "d").await;
    let one = steps(async |step: TaskStep| {
        let text = format!("{} ", step.from.offset);
        let to = step.from.offset + 10;
        step.commit(says(&text, to), None).await?;
        Ok(())
    });
    d.drain(at(0), one.clone()).await.unwrap();
    for _ in 0..RESTART_LIMIT {
        let began = Arc::new(Notify::new());
        let dies = steps({
            let began = began.clone();
            move |_| {
                let began = began.clone();
                async move {
                    began.notify_one();
                    std::future::pending().await
                }
            }
        });
        let c = log.chat("c");
        tokio::spawn(async move { c.drain(at(0), dies).await });
        began.notified().await;
        folder = killed(folder.path());
        log = opened(folder.path());
    }
    let (c, d) = (log.chat("c"), log.chat("d"));
    c.drain(at(0), one.clone()).await.unwrap_err();
    has_failed(&c, "cut off").await;

    d.drain(at(10), one).await.unwrap();
    assert_eq!(said(&d).await, "0 10 ");
    assert!(end_of(&d).await.is_none());
}

#[tokio::test]
async fn a_step_that_a_daemon_did_not_finish_is_done_again_from_where_the_last_one_stopped() {
    let (folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let second = Arc::new(Notify::new());
    let dies = steps({
        let second = second.clone();
        move |step: TaskStep| {
            let second = second.clone();
            async move {
                if step.from.offset > 0 {
                    second.notify_one();
                    std::future::pending::<()>().await;
                }
                step.commit(says("one ", 10), Some(10)).await?;
                Ok(())
            }
        }
    });
    tokio::spawn(async move { chat.drain(at(0), dies).await });
    second.notified().await;

    let left = killed(folder.path());
    let log = opened(left.path());
    let chat = log.chat("c");
    let goes_on = steps(async |step: TaskStep| {
        assert_eq!(step.from, at(10));
        step.commit(says("two", 20), None).await?;
        Ok(())
    });
    chat.drain(at(0), goes_on).await.unwrap();
    assert_eq!(said(&chat).await, "one two");
}

#[tokio::test]
async fn a_storage_that_fails_in_a_step_is_not_tried_again_until_something_is_asked() {
    let (folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let file = Connection::open(folder.path().join("chat-sessions/c.db")).unwrap();
    file.execute_batch(
        "CREATE TRIGGER refuses BEFORE INSERT ON document_contents BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .unwrap();
    let begun = Arc::new(AtomicUsize::new(0));
    let once = steps({
        let begun = begun.clone();
        move |step: TaskStep| {
            begun.fetch_add(1, Ordering::Relaxed);
            async move {
                step.commit(says("done", 10), None).await?;
                Ok(())
            }
        }
    });
    let failed = chat.drain(at(0), once.clone()).await.unwrap_err();
    assert!(is_storage_failure(&failed), "{failed}");
    file.execute_batch("DROP TRIGGER refuses").unwrap();
    drop(file);

    let failed = chat.drain(at(0), once.clone()).await.unwrap_err();
    assert!(is_storage_failure(&failed), "{failed}");
    assert_eq!(begun.load(Ordering::Relaxed), 1);

    log.asked("c");
    chat.drain(at(0), once).await.unwrap();
    assert_eq!(said(&chat).await, "done");
    assert!(end_of(&chat).await.is_none());
}

/// What a chat's log on the disk may grow to, a little past the 4,000 pages at which a commit waits for the disk.
const LOG_AT_MOST: u64 = 5000 * 4096;

#[tokio::test]
async fn a_long_turn_does_not_grow_the_log_of_its_chat_without_end() {
    let (folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let wal = folder.path().join("chat-sessions/c.db-wal");
    let largest = Arc::new(AtomicU64::new(0));
    let rounds = 30;
    let reads = steps({
        let largest = largest.clone();
        move |step: TaskStep| {
            let size = fs::metadata(&wal).unwrap().len();
            largest.fetch_max(size, Ordering::Relaxed);
            async move {
                let round = step.from.offset;
                let said = Assistant {
                    text: "x".repeat(1 << 20),
                    ..Assistant::default()
                };
                let batch = Batch {
                    entries: vec![Change::Add(Add {
                        id: format!("round {round}"),
                        data: Data::Assistant(said),
                    })],
                    journal: Some(at(round + 1)),
                    ..Batch::default()
                };
                step.commit(batch, (round < rounds).then_some(round + 1))
                    .await?;
                Ok(())
            }
        }
    });
    chat.drain(at(0), reads).await.unwrap();
    let largest = largest.load(Ordering::Relaxed);
    assert!(largest <= LOG_AT_MOST, "the log grew to {largest} bytes");
}

/// Sessions that nothing asks of close past this many.
const OPEN_SESSIONS: usize = 16;

fn sessions_open(folder: &Path) -> usize {
    let files = fs::read_dir(folder.join("chat-sessions")).unwrap();
    let names = files.map(|file| file.unwrap().file_name());
    names
        .filter(|name| name.to_str().unwrap().ends_with("-wal"))
        .count()
}

#[tokio::test]
async fn sessions_stay_open_for_their_steps_and_the_surplus_closes_as_the_steps_end() {
    let (folder, log) = new_log();
    let chats = OPEN_SESSIONS + 4;
    let (began, goes_on) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
    let slow = steps({
        let (began, goes_on) = (began.clone(), goes_on.clone());
        move |step: TaskStep| {
            let (began, goes_on) = (began.clone(), goes_on.clone());
            async move {
                began.add_permits(1);
                goes_on.acquire().await?.forget();
                step.commit(says("done", 10), None).await?;
                Ok(())
            }
        }
    });
    let mut draining = Vec::new();
    for at_chat in 0..chats {
        let chat = answering(&log, &format!("c{at_chat}")).await;
        let slow = slow.clone();
        draining.push(tokio::spawn(async move { chat.drain(at(0), slow).await }));
        began.acquire().await.unwrap().forget();
    }
    assert_eq!(sessions_open(folder.path()), chats);

    goes_on.add_permits(chats);
    for drained in draining {
        drained.await.unwrap().unwrap();
    }
    log.chat("nobody").head().await.unwrap();
    assert_eq!(sessions_open(folder.path()), OPEN_SESSIONS);
}

#[tokio::test]
async fn a_session_whose_last_daemon_died_in_a_step_closes_once_that_step_is_done() {
    let (folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let began = Arc::new(Notify::new());
    let dies = steps({
        let began = began.clone();
        move |_| {
            began.notify_one();
            std::future::pending()
        }
    });
    tokio::spawn(async move { chat.drain(at(0), dies).await });
    began.notified().await;

    let left = killed(folder.path());
    let log = opened(left.path());
    let chat = log.chat("c");
    let before = chat.head().await.unwrap().position;
    let one = steps(async |step: TaskStep| {
        step.commit(says("done", 10), None).await?;
        Ok(())
    });
    chat.finish(one).await.unwrap();
    chat.wait(&CancelCtx::background(), before).await.unwrap();
    assert_eq!(said(&chat).await, "done");
    for at_chat in 0..OPEN_SESSIONS {
        answering(&log, &format!("d{at_chat}")).await;
    }
    log.chat("nobody").head().await.unwrap();
    let is_open = left.path().join("chat-sessions/c.db-wal").exists();
    assert!(!is_open, "the session of the chat stays open");
}
