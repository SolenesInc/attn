//! Chats that are kept in kernel sessions in place of the chat log.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use attn_harness::chatlog::{
    Add, Assistant, Batch, Change, Chat, Data, End, FILE_NAME, Log, Outcome, User,
    is_storage_failure,
};
use attn_rt::CancelCtx;
use attn_rt::bus::Logf;
use attn_rt::files::here;
use rusqlite::Connection;
use tempfile::TempDir;

fn in_sessions(path: &Path) -> Log {
    saying(path, Arc::new(|_| {}))
}

fn saying(path: &Path, logf: Logf) -> Log {
    here(|fs| Log::open_in_sessions(fs, path.to_str().unwrap(), logf)).unwrap()
}

fn new_log() -> (TempDir, PathBuf, Log) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(FILE_NAME);
    let log = in_sessions(&path);
    (folder, path, log)
}

/// A run that has ended, and an answer that still grows.
fn runs(name: &str) -> Batch {
    let add = |id: &str, data| {
        Change::Add(Add {
            id: format!("{id}/{name}"),
            data,
        })
    };
    let end = End {
        outcome: Outcome::ANSWERED,
        ..End::default()
    };
    Batch {
        entries: vec![
            add("user", Data::User(User::default())),
            add("end", Data::End(end)),
            add("open", Data::Assistant(Assistant::default())),
        ],
        ..Batch::default()
    }
}

fn grows(name: &str) -> Batch {
    Batch {
        entries: vec![Change::Append {
            id: format!("open/{name}"),
            text: "more ".into(),
        }],
        ..Batch::default()
    }
}

fn runs_as(agent_session: &str) -> Batch {
    Batch {
        agent_session: agent_session.into(),
        ..Batch::default()
    }
}

async fn entries(chat: &Chat) -> Vec<(i64, String, String)> {
    let read = chat.changed(0).await.unwrap();
    let words = |data: &Data| match data {
        Data::Assistant(said) => said.text.clone(),
        _ => String::new(),
    };
    let entries = read.entries.into_iter();
    entries
        .map(|entry| (entry.seq, words(&entry.data), entry.id))
        .collect()
}

#[tokio::test]
async fn an_answer_that_grew_reads_the_same_after_a_restart() {
    let (_folder, path, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    for _ in 0..200 {
        chat.commit(grows("1")).await.unwrap();
    }
    let before = entries(&chat).await;
    assert_eq!(before[2].1, "more ".repeat(200));
    log.close().await;

    let log = in_sessions(&path);
    assert_eq!(entries(&log.chat("c")).await, before);
    assert!(!path.exists(), "the chat log was made");
}

#[tokio::test]
async fn a_change_that_the_disk_refuses_is_not_there_and_the_next_one_is() {
    let (folder, _, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    let before = entries(&chat).await;

    let file = Connection::open(folder.path().join("chat-sessions/c.db")).unwrap();
    file.execute_batch(
        "CREATE TRIGGER refuses BEFORE INSERT ON document_contents BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .unwrap();
    let refused = chat.commit(runs("2")).await.unwrap_err();
    assert!(refused.to_string().contains("refused"), "{refused}");
    assert!(is_storage_failure(&refused));
    file.execute_batch("DROP TRIGGER refuses").unwrap();
    drop(file);

    assert_eq!(entries(&chat).await, before);
    chat.commit(runs("2")).await.unwrap();
    assert_eq!(entries(&chat).await.len(), 6);
}

#[tokio::test]
async fn a_batch_that_contradicts_the_chat_leaves_nothing_of_itself() {
    let (_folder, _, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    let (head, before) = (chat.head().await.unwrap(), entries(&chat).await);
    let mut batch = runs("2");
    batch.agent_session = "another".into();
    batch.answered = vec![7];
    let refused = chat.commit(batch).await.unwrap_err();
    assert!(!is_storage_failure(&refused));
    assert_eq!(entries(&chat).await, before);
    assert_eq!(chat.head().await.unwrap(), head);
}

#[tokio::test]
async fn a_closed_log_has_no_session_open() {
    let (folder, _, log) = new_log();
    log.chat("c").commit(runs("1")).await.unwrap();
    log.chat("d").commit(runs("1")).await.unwrap();
    log.close().await;
    let left = fs::read_dir(folder.path().join("chat-sessions")).unwrap();
    let mut left: Vec<_> = left.map(|file| file.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(
        left,
        ["c.db", "d.db"],
        "SQLite deletes the other files when it closes the last connection"
    );
}

#[tokio::test]
async fn a_chat_at_rest_has_no_session_open_and_goes_on_when_asked() {
    let (folder, _, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    let before = entries(&chat).await;
    let sessions = folder.path().join("chat-sessions");
    let files = || fs::read_dir(&sessions).unwrap().count();
    assert!(files() > 1);
    chat.rest().await.unwrap();
    assert_eq!(files(), 1);
    assert_eq!(entries(&chat).await, before);
    chat.commit(grows("1")).await.unwrap();
    assert_eq!(entries(&chat).await[2].1, "more ");
}

/// Refuses what the SQL names on a database of the test's own. The guard lets it through again.
fn refuses(file: &Path, what: &str) -> Connection {
    let db = Connection::open(file).unwrap();
    let refuse = "BEGIN SELECT RAISE(ABORT, 'refused'); END";
    db.execute_batch(&format!("CREATE TRIGGER refuses BEFORE {what} {refuse}"))
        .unwrap();
    db
}

#[tokio::test]
async fn a_change_that_is_stored_is_told_when_the_list_of_holders_refuses_to_forget() {
    let (folder, _, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs_as("old")).await.unwrap();
    let _refuses = refuses(&folder.path().join("chat-holders.db"), "DELETE ON holder");

    let head = chat.commit(runs_as("new")).await.unwrap();
    assert_eq!(head.agent_session, "new");
    chat.wait(&CancelCtx::background(), head.position - 1)
        .await
        .unwrap();
    assert_eq!(chat.head().await.unwrap(), head);
}

#[tokio::test]
async fn a_chat_does_not_hold_the_session_of_a_change_that_the_disk_refused() {
    let (folder, _, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs_as("old")).await.unwrap();
    let session = folder.path().join("chat-sessions/c.db");
    let refuses = refuses(&session, "INSERT ON document_contents");
    chat.commit(runs_as("new")).await.unwrap_err();
    refuses.execute_batch("DROP TRIGGER refuses").unwrap();

    assert!(log.holding("new").await.unwrap().is_empty());
    assert_eq!(log.holding("old").await.unwrap(), ["c"]);
}

#[tokio::test]
async fn reading_a_chat_that_wrote_much_asks_nothing_of_the_disk() {
    let folder = tempfile::tempdir().unwrap();
    let said = Arc::new(Mutex::new(Vec::new()));
    let says = said.clone();
    let logf: Logf = Arc::new(move |line| says.lock().unwrap().push(line));
    let log = saying(&folder.path().join(FILE_NAME), logf);
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    let much = Change::Append {
        id: "open/1".into(),
        text: "more ".repeat(5 << 20),
    };
    let much = Batch {
        entries: vec![much],
        ..Batch::default()
    };
    chat.commit(much).await.unwrap();
    chat.head().await.unwrap();

    let file = folder.path().join("chat-sessions/c.db");
    fs::rename(&file, folder.path().join("moved.db")).unwrap();
    fs::create_dir(&file).unwrap();
    for _ in 0..3 {
        chat.head().await.unwrap();
    }
    let said = said.lock().unwrap();
    assert!(said.is_empty(), "a read wrote to the file: {said:?}");
}

#[tokio::test]
async fn reading_a_chat_that_is_not_there_makes_no_session() {
    let (folder, _, log) = new_log();
    assert_eq!(log.chat("c").head().await.unwrap().position, 0);
    let sessions = fs::read_dir(folder.path().join("chat-sessions")).unwrap();
    assert_eq!(sessions.count(), 0);
}

#[tokio::test]
async fn a_removed_chat_leaves_no_session_and_a_new_one_of_its_name_begins_empty() {
    let (folder, _, log) = new_log();
    log.chat("c").commit(runs("1")).await.unwrap();
    let sessions = folder.path().join("chat-sessions");
    let files = || fs::read_dir(&sessions).unwrap().count();
    assert!(files() > 0);
    log.remove("c").await.unwrap();
    assert_eq!(files(), 0);

    let chat = log.chat("c");
    chat.commit(runs("2")).await.unwrap();
    assert_eq!(entries(&chat).await.len(), 3);
}

#[tokio::test]
async fn the_chats_of_an_agents_session_are_found_until_they_leave_it() {
    let (_folder, path, log) = new_log();
    for chat in ["c", "d", "e"] {
        log.chat(chat).commit(runs_as("held")).await.unwrap();
    }
    log.chat("d").commit(runs_as("other")).await.unwrap();
    log.remove("e").await.unwrap();
    assert_eq!(log.holding("held").await.unwrap(), ["c"]);
    log.close().await;

    let log = in_sessions(&path);
    assert_eq!(log.holding("held").await.unwrap(), ["c"]);
    assert_eq!(log.holding("other").await.unwrap(), ["d"]);
}
