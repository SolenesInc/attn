//! Chats that are kept in kernel sessions in place of the chat log.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_harness::chatlog::{
    Add, Assistant, Batch, Change, Chat, Data, End, FILE_NAME, Log, Outcome, User,
    is_storage_failure,
};
use attn_rt::files::here;
use rusqlite::Connection;
use tempfile::TempDir;

fn in_sessions(path: &Path) -> Log {
    here(|fs| Log::open_in_sessions(fs, path.to_str().unwrap(), Arc::new(|_| {}))).unwrap()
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
