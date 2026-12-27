//! The kernel sessions that a chat log keeps beside itself.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_harness::chatlog::{
    Add, Assistant, Batch, Change, Chat, Data, End, FILE_NAME, KeptRows, Log, Outcome, User,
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
            text: "more".into(),
        }],
        ..Batch::default()
    }
}

/// The rows of the chat, which its session must have too.
async fn in_both(chat: &Chat) -> KeptRows {
    let [log, session] = chat.in_both_stores().await.unwrap().unwrap();
    assert_eq!(log, session);
    log
}

#[tokio::test]
async fn a_chat_that_went_on_without_its_session_is_whole_in_it_with_the_next_change() {
    let (_folder, path, log) = new_log();
    log.chat("c").commit(runs("1")).await.unwrap();
    in_both(&log.chat("c")).await;
    log.close().await;
    drop(log);

    let without = here(|fs| Log::open(fs, path.to_str().unwrap(), Arc::new(|_| {}))).unwrap();
    without.chat("c").commit(runs("2")).await.unwrap();
    without.chat("old").commit(runs("1")).await.unwrap();
    without.close().await;

    let log = in_sessions(&path);
    for (chat, entries) in [("c", 6), ("old", 3)] {
        let chat = log.chat(chat);
        chat.commit(grows("1")).await.unwrap();
        assert_eq!(in_both(&chat).await["entry"].len(), entries);
    }
}

#[tokio::test]
async fn a_change_that_the_session_refuses_is_in_neither_store_and_the_next_one_is_in_both() {
    let (folder, _, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    let before = in_both(&chat).await;

    let file = Connection::open(folder.path().join("chat-sessions/c.db")).unwrap();
    let on_each_table = |sql: &str| {
        let make = format!(
            "SELECT group_concat(replace('{sql}', '?', name), ' ') FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'"
        );
        let batch: String = file.query_row(&make, [], |row| row.get(0)).unwrap();
        file.execute_batch(&batch).unwrap();
    };
    on_each_table(
        "CREATE TRIGGER refuse_? BEFORE INSERT ON ? BEGIN SELECT RAISE(ABORT, ''refused''); END;",
    );
    let refused = chat.commit(runs("2")).await.unwrap_err();
    assert!(refused.to_string().contains("refused"), "{refused}");
    assert!(is_storage_failure(&refused));
    on_each_table("DROP TRIGGER refuse_?;");
    drop(file);

    assert_eq!(in_both(&chat).await, before);
    chat.commit(runs("2")).await.unwrap();
    assert_eq!(in_both(&chat).await["entry"].len(), 6);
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
async fn a_removed_chat_leaves_no_session_and_a_new_one_of_its_name_begins_empty() {
    let (folder, path, log) = new_log();
    log.chat("c").commit(runs("1")).await.unwrap();
    let sessions = folder.path().join("chat-sessions");
    let files = || fs::read_dir(&sessions).unwrap().count();
    assert!(files() > 0);
    log.remove("c").await.unwrap();
    assert_eq!(files(), 0);

    let chat = log.chat("c");
    chat.commit(runs("2")).await.unwrap();
    assert_eq!(in_both(&chat).await["entry"].len(), 3);
    log.close().await;
    drop((chat, log));

    let without = here(|fs| Log::open(fs, path.to_str().unwrap(), Arc::new(|_| {}))).unwrap();
    without.remove("c").await.unwrap();
    assert!(!sessions.join("c.db").exists());
}
