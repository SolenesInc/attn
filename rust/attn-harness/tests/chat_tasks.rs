//! What a chat keeps of its agent's journal while steps fail, panic, or take the daemon with them.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, AgentWork, Assistant, Batch, Change, Chat, CompactTrigger, Data, End, Ending, Failure,
    FailureKind, Input, InputChange, Log, Mark, Next, NoticeEvent, Outcome, TaskStep, User,
    is_storage_failure,
};
use attn_harness::harness::{Choice, TurnUse};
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

    fn switch(self: Arc<Self>, _: String, step: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin((self.0)(step))
    }

    fn go_back(
        self: Arc<Self>,
        _: String,
        step: TaskStep,
    ) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin((self.0)(step))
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
        let next = match from < 20 {
            true => Next::GoOn(from + 10),
            false => Next::Done,
        };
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
async fn a_step_that_fails_returns_the_persons_waiting_words_and_drops_queued_compacts() {
    let (_folder, log) = new_log();
    let chat = log.chat("c");
    let add = |id: &str, data| {
        Change::Add(Add {
            id: id.into(),
            data,
        })
    };
    let batch = Batch {
        entries: vec![
            add("user", Data::User(User::default())),
            add("answer", Data::Assistant(Assistant::default())),
        ],
        inputs: vec![
            InputChange::Take(Box::new(Input {
                id: "person-1".into(),
                text: "first waiting".into(),
                comes_back: true,
                ..Input::default()
            })),
            InputChange::Take(Box::new(Input {
                id: "compact-1".into(),
                compact: CompactTrigger::REQUEST,
                ..Input::default()
            })),
            InputChange::Take(Box::new(Input {
                id: "bot-1".into(),
                text: "from a bot".into(),
                turn: TurnUse::Interrupt,
                comes_back: false,
                ..Input::default()
            })),
            InputChange::Take(Box::new(Input {
                id: "person-2".into(),
                text: "second waiting".into(),
                comes_back: true,
                ..Input::default()
            })),
        ],
        journal: Some(at(0)),
        ..Batch::default()
    };
    chat.commit(batch).await.unwrap();
    let fails = steps(async |_| Err("the line says nothing".into()));
    let _ = chat.drain(at(0), fails).await.unwrap_err();

    let owed: Vec<_> = chat
        .owed_words()
        .await
        .unwrap()
        .into_iter()
        .map(|input| input.text)
        .collect();
    assert_eq!(owed, ["first waiting", "second waiting"]);

    let stored = chat.stored().await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, "bot-1");
    assert_eq!(stored[0].turn, TurnUse::Interrupt);
    assert!(chat.due().await.unwrap().is_empty());

    let page = chat.page(0, 10).await.unwrap();
    let compact_pos = page
        .entries
        .iter()
        .position(|entry| {
            matches!(
                &*entry.data,
                Data::Notice(notice)
                    if notice.event == NoticeEvent::COMPACTION_FAILED
                        && notice
                            .compaction
                            .as_ref()
                            .is_some_and(|c| c.message.is_empty())
            )
        })
        .expect("dropped compact left no reasonless compaction_failed notice");
    let end_pos = page
        .entries
        .iter()
        .position(|entry| matches!(&*entry.data, Data::End(end) if end.failure.is_some()))
        .expect("no failed end");
    assert!(compact_pos < end_pos, "compaction_failed must precede End");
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
                step.commit(says("done", 10), Next::Done).await?;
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
        step.commit(says(&text, to), Next::Done).await?;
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
async fn a_step_that_took_each_daemon_with_it_ends_its_run_also_when_a_switch_went_the_same_way() {
    let (mut folder, mut log) = new_log();
    answering(&log, "c").await;
    for _ in 0..RESTART_LIMIT {
        let began = Arc::new(Semaphore::new(0));
        let dies = steps({
            let began = began.clone();
            move |_| {
                began.add_permits(1);
                std::future::pending()
            }
        });
        let (left, reads) = (log.chat("c"), log.chat("c"));
        let switches = dies.clone();
        tokio::spawn(async move { left.switch("codex", "pi", switches).await });
        began.acquire().await.unwrap().forget();
        tokio::spawn(async move { reads.drain(at(0), dies).await });
        began.acquire().await.unwrap().forget();
        folder = killed(folder.path());
        log = opened(folder.path());
    }
    let chat = log.chat("c");
    let never = steps(async |_| panic!("both were given up"));
    chat.drain(at(0), never).await.unwrap_err();
    has_failed(&chat, "cut off").await;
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
                step.commit(says("one ", 10), Next::GoOn(10)).await?;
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
        step.commit(says("two", 20), Next::Done).await?;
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
                step.commit(says("done", 10), Next::Done).await?;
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
                let next = match round < rounds {
                    true => Next::GoOn(round + 1),
                    false => Next::Done,
                };
                step.commit(batch, next).await?;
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
                step.commit(says("done", 10), Next::Done).await?;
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
        step.commit(says("done", 10), Next::Done).await?;
        Ok(())
    });
    chat.drain(at(0), one).await.unwrap();
    chat.wait(&CancelCtx::background(), before).await.unwrap();
    assert_eq!(said(&chat).await, "done");
    for at_chat in 0..OPEN_SESSIONS {
        answering(&log, &format!("d{at_chat}")).await;
    }
    log.chat("nobody").head().await.unwrap();
    let is_open = left.path().join("chat-sessions/c.db-wal").exists();
    assert!(!is_open, "the session of the chat stays open");
}

/// What a chat's log on the disk may grow to for each line of an answer: twice the 7 pages that a line took on 2026-12-28. It took 24
/// while each line had a task of its own.
const LOG_FOR_A_LINE: u64 = 14 * 4096;

/// Work that stores a line each time it is asked to read on.
fn a_line_each_time() -> Arc<dyn AgentWork> {
    let has_read = Arc::new(AtomicBool::new(false));
    steps(move |step: TaskStep| {
        let has_read = has_read.clone();
        async move {
            if !has_read.fetch_xor(true, Ordering::Relaxed) {
                let to = step.from.offset + 10;
                step.commit(says("line ", to), Next::GoOn(to)).await?;
            }
            Ok(())
        }
    })
}

#[tokio::test]
async fn an_answer_that_streams_writes_little_for_each_line() {
    let (folder, log) = new_log();
    let chat = answering(&log, "c").await;
    let wal = folder.path().join("chat-sessions/c.db-wal");
    let before = fs::metadata(&wal).unwrap().len();
    let (reads, lines) = (a_line_each_time(), 20);
    for _ in 0..lines {
        chat.drain(at(0), reads.clone()).await.unwrap();
    }
    assert_eq!(said(&chat).await, "line ".repeat(lines));
    let grew = fs::metadata(&wal).unwrap().len() - before;
    let most = LOG_FOR_A_LINE * lines as u64;
    assert!(grew <= most, "{lines} lines took {grew} bytes");
}

#[tokio::test]
async fn a_run_whose_agent_is_silent_through_more_daemons_than_the_limit_goes_on() {
    let (mut folder, mut log) = new_log();
    let chat = answering(&log, "c").await;
    chat.drain(at(0), a_line_each_time()).await.unwrap();
    for _ in 0..=RESTART_LIMIT {
        folder = killed(folder.path());
        log = opened(folder.path());
        let silent = steps(async |_| Ok(()));
        log.chat("c").drain(at(10), silent).await.unwrap();
    }
    let chat = log.chat("c");
    chat.drain(at(10), a_line_each_time()).await.unwrap();
    assert_eq!(said(&chat).await, "line line ");
    assert!(end_of(&chat).await.is_none());
}

#[tokio::test]
async fn a_daemon_that_died_while_the_agent_was_silent_does_not_count_for_the_step_after_it() {
    let (mut folder, mut log) = new_log();
    let chat = answering(&log, "c").await;
    chat.drain(at(0), a_line_each_time()).await.unwrap();
    for nth in 1..=RESTART_LIMIT {
        folder = killed(folder.path());
        log = opened(folder.path());
        let began = Arc::new(Notify::new());
        let dies = steps({
            let began = began.clone();
            move |_| {
                began.notify_one();
                std::future::pending()
            }
        });
        let chat = log.chat("c");
        let mut drained = tokio::spawn(async move { chat.drain(at(10), dies).await });
        tokio::select! {
            () = began.notified() => {}
            ended = &mut drained => panic!("the run ended in daemon {nth} of the step: {ended:?}"),
        }
    }
    folder = killed(folder.path());
    let chat = opened(folder.path()).chat("c");
    chat.drain(at(10), a_line_each_time()).await.unwrap_err();
    has_failed(&chat, "cut off").await;
}

#[tokio::test]
async fn a_drain_that_waited_as_its_daemon_died_reads_only_once_it_is_asked_to() {
    let (folder, log) = new_log();
    let chat = answering(&log, "c").await;
    chat.drain(at(0), a_line_each_time()).await.unwrap();
    let left = killed(folder.path());
    let log = opened(left.path());
    let chat = log.chat("c");
    let never_ends = steps(async |_| std::future::pending().await);
    chat.finish(never_ends).await.unwrap();
    for at_chat in 0..OPEN_SESSIONS {
        answering(&log, &format!("d{at_chat}")).await;
    }
    log.chat("nobody").head().await.unwrap();
    let is_open = left.path().join("chat-sessions/c.db-wal").exists();
    assert!(!is_open, "the drain reads though nobody asked it to");

    chat.drain(at(10), a_line_each_time()).await.unwrap();
    assert_eq!(said(&chat).await, "line line ");
}

/// An agent that can be stopped.
struct Stoppable(Arc<dyn AgentWork>);

impl AgentWork for Stoppable {
    fn drain(self: Arc<Self>, step: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        self.0.clone().drain(step)
    }

    fn start(
        self: Arc<Self>,
        agent: String,
        step: TaskStep,
    ) -> BoxFuture<'static, Result<(), Error>> {
        self.0.clone().start(agent, step)
    }

    fn stop(self: Arc<Self>, _: String) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn go_back(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing goes back") })
    }

    fn switch(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing switches") })
    }
}

#[tokio::test]
async fn a_chat_whose_agent_is_stopped_after_its_session_closed_in_a_run_goes_on() {
    let (folder, log) = new_log();
    let chat = answering(&log, "c").await;
    chat.drain(at(0), a_line_each_time()).await.unwrap();
    for at_chat in 0..OPEN_SESSIONS {
        answering(&log, &format!("d{at_chat}")).await;
    }
    log.chat("nobody").head().await.unwrap();
    assert!(!folder.path().join("chat-sessions/c.db-wal").exists());

    let is_stopped = Arc::new(Semaphore::new(0));
    let after_the_stop = steps({
        let is_stopped = is_stopped.clone();
        move |step: TaskStep| {
            let is_stopped = is_stopped.clone();
            async move {
                let _stopped = is_stopped.acquire().await?;
                if step.from.offset == 10 {
                    step.commit(says("and on", 20), Next::GoOn(20)).await?;
                }
                Ok(())
            }
        }
    });
    let work = Arc::new(Stoppable(after_the_stop));
    chat.stop(JOURNAL, work.clone()).await.unwrap();
    is_stopped.add_permits(1);
    chat.drain(at(10), work).await.unwrap();
    assert_eq!(said(&chat).await, "line and on");
    assert!(end_of(&chat).await.is_none());
}

#[tokio::test]
async fn a_step_that_fails_after_the_chat_waited_for_its_agent_ends_the_run() {
    let (_folder, log) = new_log();
    let chat = answering(&log, "c").await;
    chat.drain(at(0), a_line_each_time()).await.unwrap();
    let fails = steps(async |_| Err("the line says nothing".into()));
    let failed = chat.drain(at(10), fails).await.unwrap_err();
    assert_eq!(failed.to_string(), "the line says nothing");
    has_failed(&chat, "the line says nothing").await;
}

#[tokio::test]
async fn sessions_whose_agents_are_silent_in_a_run_close_and_go_on_with_the_next_line() {
    let (folder, log) = new_log();
    let reads = a_line_each_time();
    let mut chats = Vec::new();
    for at_chat in 0..OPEN_SESSIONS + 4 {
        let chat = answering(&log, &format!("c{at_chat}")).await;
        chat.drain(at(0), reads.clone()).await.unwrap();
        chats.push(chat);
    }
    log.chat("nobody").head().await.unwrap();
    assert_eq!(sessions_open(folder.path()), OPEN_SESSIONS);
    for chat in chats {
        chat.drain(at(10), reads.clone()).await.unwrap();
        assert_eq!(said(&chat).await, "line line ");
        assert!(end_of(&chat).await.is_none());
    }
}

#[tokio::test]
async fn commit_step_drops_queued_compacts_when_leaving_and_returns_them() {
    let (_folder, log) = new_log();
    let chat = log.chat("c");
    let add = |id: &str, data| {
        Change::Add(Add {
            id: id.into(),
            data,
        })
    };
    chat.commit(Batch {
        entries: vec![
            add("user", Data::User(User::default())),
            add("answer", Data::Assistant(Assistant::default())),
        ],
        inputs: vec![InputChange::TakeFirst(vec![Input {
            id: "compact-queued".into(),
            compact: CompactTrigger::REQUEST,
            ..Input::default()
        }])],
        journal: Some(at(0)),
        leaving: Some(Choice {
            harness: "codex".into(),
            ..Choice::default()
        }),
        ..Batch::default()
    })
    .await
    .unwrap();

    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Arc::new(tokio::sync::Mutex::new(Some(tx)));
    let fail_run = steps(move |step: TaskStep| {
        let tx = tx.clone();
        async move {
            let committed = step
                .commit_step(
                    Batch {
                        entries: vec![Change::Add(Add {
                            id: "end-1".into(),
                            data: Data::End(End::failed(Failure::new(
                                FailureKind::Overloaded,
                                "upstream 503",
                            ))),
                        })],
                        journal: Some(at(10)),
                        ..Batch::default()
                    },
                    Next::Done,
                )
                .await?;
            if let Some(tx) = tx.lock().await.take() {
                let _ = tx.send(committed.dropped_compactions);
            }
            Ok(())
        }
    });
    chat.drain(at(0), fail_run).await.unwrap();

    let dropped = rx.await.unwrap();
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(dropped[0].id, "compact-queued");
    assert_eq!(dropped[0].why, "upstream 503");
    assert!(chat.stored().await.unwrap().is_empty());
    let notice = chat
        .entry("n/unsent/c/compact-queued")
        .await
        .unwrap()
        .expect("missing compaction_failed notice");
    match &*notice.data {
        Data::Notice(n) => {
            assert_eq!(n.event, NoticeEvent::COMPACTION_FAILED);
            assert_eq!(n.compaction.as_ref().unwrap().message, "");
        }
        other => panic!("expected notice, got {other:?}"),
    }
}

#[tokio::test]
async fn give_up_silent_with_no_open_run_keeps_standing_failure_and_new_words() {
    let (_folder, log) = new_log();
    let chat = log.chat("c");
    let add = |id: &str, data| {
        Change::Add(Add {
            id: id.into(),
            data,
        })
    };
    chat.commit(Batch {
        entries: vec![
            add("user", Data::User(User::default())),
            add(
                "end-standing",
                Data::End(End::failed(Failure::new(
                    FailureKind::RateLimited,
                    "Weekly limit",
                ))),
            ),
        ],
        journal: Some(at(0)),
        ending: Some(Ending {
            again: false,
            at: 50,
        }),
        ..Batch::default()
    })
    .await
    .unwrap();
    chat.commit(Batch {
        inputs: vec![InputChange::Take(Box::new(Input {
            id: "after-failure".into(),
            text: "try again".into(),
            comes_back: true,
            ..Input::default()
        }))],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert!(!chat.head().await.unwrap().waits_after_failure);

    let silent = steps(move |step: TaskStep| async move {
        step.give_up_silent("did not end".into(), 100).await?;
        Ok(())
    });
    let err = chat.drain(at(0), silent).await.unwrap_err();
    assert_eq!(err.to_string(), "did not end");

    let ends = chat.every_end().await.unwrap().entries;
    assert_eq!(ends.len(), 1, "must not append agent_silent end");
    let end = end_of(&chat).await.unwrap();
    assert_eq!(end.failure.unwrap().kind, FailureKind::RateLimited);
    assert!(
        chat.owed_words().await.unwrap().is_empty(),
        "new words arriving while ending must not be returned on END_TRIPWIRE"
    );
    let stored: Vec<_> = chat
        .stored()
        .await
        .unwrap()
        .into_iter()
        .map(|input| input.id)
        .collect();
    assert_eq!(stored, ["after-failure"]);
}
