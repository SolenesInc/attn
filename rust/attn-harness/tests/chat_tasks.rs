//! What a chat keeps of its agent's journal while steps fail, panic, or take the daemon with them.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::Path;
use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, Assistant, Batch, Change, Chat, Data, Drain, Drained, End, FailureKind, Input,
    InputChange, Log, Mark, Outcome, Turn, User,
};
use attn_rt::files::here;
use futures_util::future::BoxFuture;
use tempfile::TempDir;
use tokio::sync::Notify;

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

impl<F, W> Drain for Steps<F>
where
    F: Fn(Turn) -> W + Send + Sync,
    W: Future<Output = Result<(), Error>> + Send + 'static,
{
    fn drain(self: Arc<Self>, turn: Turn) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin((self.0)(turn))
    }
}

fn steps<W>(step: impl Fn(Turn) -> W + Send + Sync + 'static) -> Arc<dyn Drain>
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
    let reads = steps(async |turn: Turn| {
        let from = turn.from.offset;
        let next = (from < 20).then_some(from + 10);
        turn.commit(says(&format!("{from} "), from + 10), next)
            .await?;
        Ok(())
    });
    assert_eq!(chat.drain(at(0), reads).await.unwrap(), Drained::Done);
    assert_eq!(said(&chat).await, "0 10 20 ");
    assert_eq!(chat.head().await.unwrap().journal, at(30));
}

#[tokio::test]
async fn a_step_that_fails_ends_its_run_and_leaves_the_message_that_waits() {
    let (_folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let fails = steps(async |_| Err("the line says nothing".into()));
    let drained = chat.drain(at(0), fails).await.unwrap();
    assert_eq!(drained, Drained::Failed("the line says nothing".into()));
    has_failed(&chat, "the line says nothing").await;
}

#[tokio::test]
async fn a_step_that_panics_ends_its_own_run_while_another_chat_is_in_a_step() {
    let (_folder, log) = new_log();
    let (c, d) = (answering(&log, "c").await, answering(&log, "d").await);
    let (began, goes_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let slow = steps({
        let (began, goes_on) = (began.clone(), goes_on.clone());
        move |turn: Turn| {
            let (began, goes_on) = (began.clone(), goes_on.clone());
            async move {
                began.notify_one();
                goes_on.notified().await;
                turn.commit(says("done", 10), None).await?;
                Ok(())
            }
        }
    });
    let slowly = tokio::spawn(async move { (d.drain(at(0), slow).await.unwrap(), d) });
    began.notified().await;

    let panics = steps(async |_| panic!("the mapper does not know the line"));
    let drained = c.drain(at(0), panics).await.unwrap();
    assert!(matches!(drained, Drained::Failed(_)), "{drained:?}");
    has_failed(&c, "the mapper does not know the line").await;

    goes_on.notify_one();
    let (drained, d) = slowly.await.unwrap();
    assert_eq!(drained, Drained::Done);
    assert_eq!(said(&d).await, "done");
    assert!(end_of(&d).await.is_none());
}

#[tokio::test]
async fn a_step_that_takes_each_daemon_with_it_ends_its_run_and_not_that_of_a_chat_between_steps() {
    let (mut folder, mut log) = new_log();
    answering(&log, "c").await;
    let d = answering(&log, "d").await;
    let one = steps(async |turn: Turn| {
        let text = format!("{} ", turn.from.offset);
        let to = turn.from.offset + 10;
        turn.commit(says(&text, to), None).await?;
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
    let drained = c.drain(at(0), one.clone()).await.unwrap();
    assert!(matches!(drained, Drained::Failed(_)), "{drained:?}");
    has_failed(&c, "cut off").await;

    assert_eq!(d.drain(at(10), one).await.unwrap(), Drained::Done);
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
        move |turn: Turn| {
            let second = second.clone();
            async move {
                if turn.from.offset > 0 {
                    second.notify_one();
                    std::future::pending::<()>().await;
                }
                turn.commit(says("one ", 10), Some(10)).await?;
                Ok(())
            }
        }
    });
    tokio::spawn(async move { chat.drain(at(0), dies).await });
    second.notified().await;

    let left = killed(folder.path());
    let log = opened(left.path());
    let chat = log.chat("c");
    let goes_on = steps(async |turn: Turn| {
        assert_eq!(turn.from, at(10));
        turn.commit(says("two", 20), None).await?;
        Ok(())
    });
    assert_eq!(chat.drain(at(0), goes_on).await.unwrap(), Drained::Done);
    assert_eq!(said(&chat).await, "one two");
}
