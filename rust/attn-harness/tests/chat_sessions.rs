//! How chats are kept in kernel sessions.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use attn_harness::chatlog::{
    Add, Assistant, Batch, Change, Chat, Data, End, Log, Outcome, User, is_storage_failure,
    rows_in_session,
};
use attn_rt::bus::Logf;
use attn_rt::files::here;
use rusqlite::Connection;
use tempfile::TempDir;

fn opened(folder: &Path) -> Log {
    saying(folder, Arc::new(|_| {}))
}

fn saying(folder: &Path, logf: Logf) -> Log {
    here(|fs| Log::open(fs, folder.to_str().unwrap(), logf)).unwrap()
}

fn new_log() -> (TempDir, Log) {
    let folder = tempfile::tempdir().unwrap();
    let log = opened(folder.path());
    (folder, log)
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
    let (folder, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    for _ in 0..200 {
        chat.commit(grows("1")).await.unwrap();
    }
    let before = entries(&chat).await;
    assert_eq!(before[2].1, "more ".repeat(200));
    log.close().await;

    let log = opened(folder.path());
    assert_eq!(entries(&log.chat("c")).await, before);
}

#[tokio::test]
async fn a_storage_that_failed_is_tried_again_when_something_is_asked_of_the_chat() {
    let (folder, log) = new_log();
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

    let refused = chat.commit(runs("2")).await.unwrap_err();
    assert!(refused.to_string().contains("refused"), "{refused}");
    assert!(is_storage_failure(&refused));
    log.asked("c");
    assert_eq!(entries(&chat).await, before);
    chat.commit(runs("2")).await.unwrap();
    assert_eq!(entries(&chat).await.len(), 6);
}

#[tokio::test]
async fn a_batch_that_contradicts_the_chat_leaves_nothing_of_itself() {
    let (_folder, log) = new_log();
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

fn places_read_beside(folder: &Path) -> Vec<i64> {
    let rows = here(|fs| rows_in_session(fs, folder.to_str().unwrap(), "c"));
    let rows = rows.unwrap().unwrap();
    let places = rows["entry"].iter().map(|row| row["seq"].as_i64());
    places.map(Option::unwrap).collect()
}

#[test]
fn a_session_read_beside_its_chat_is_as_one_commit_left_it() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let commit = |name: usize| runtime.block_on(chat.commit(runs(&name.to_string())));
    commit(0).unwrap();
    let rows_of_a_commit = places_read_beside(folder.path()).len();
    std::thread::scope(|scope| {
        let writes = scope.spawn(|| {
            for name in 1..200 {
                commit(name).unwrap();
            }
        });
        while !writes.is_finished() {
            let places = places_read_beside(folder.path());
            let whole: Vec<i64> = (1..=places.len() as i64).collect();
            assert_eq!(places, whole);
            assert_eq!(places.len() % rows_of_a_commit, 0);
        }
    });
}

#[test]
fn a_commit_waits_for_another_that_has_the_session_locked_for_a_moment() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let commit = |name: usize| runtime.block_on(chat.commit(runs(&name.to_string())));
    commit(0).unwrap();
    let session = Connection::open(folder.path().join("chat-sessions/c.db")).unwrap();
    std::thread::scope(|scope| {
        let writes = scope.spawn(|| {
            for name in 1..50 {
                commit(name).unwrap();
            }
        });
        while !writes.is_finished() {
            session.execute_batch("BEGIN IMMEDIATE; COMMIT").unwrap();
        }
    });
}

#[tokio::test]
async fn a_closed_log_has_no_session_open() {
    let (folder, log) = new_log();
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

/// Refuses what the SQL names on a database of the test's own. The guard lets it through again.
fn refuses(file: &Path, what: &str) -> Connection {
    let db = Connection::open(file).unwrap();
    let refuse = "BEGIN SELECT RAISE(ABORT, 'refused'); END";
    db.execute_batch(&format!("CREATE TRIGGER refuses BEFORE {what} {refuse}"))
        .unwrap();
    db
}

#[tokio::test]
async fn a_chat_does_not_hold_the_session_of_a_change_that_the_disk_refused() {
    let (folder, log) = new_log();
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
    let log = saying(folder.path(), logf);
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
    let (folder, log) = new_log();
    assert_eq!(log.chat("c").head().await.unwrap().position, 0);
    let sessions = fs::read_dir(folder.path().join("chat-sessions")).unwrap();
    assert_eq!(sessions.count(), 0);
}

#[tokio::test]
async fn a_removed_chat_leaves_no_session_and_a_new_one_of_its_name_begins_empty() {
    let (folder, log) = new_log();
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
    let (folder, log) = new_log();
    for chat in ["c", "d", "e"] {
        log.chat(chat).commit(runs_as("held")).await.unwrap();
    }
    log.chat("d").commit(runs_as("other")).await.unwrap();
    log.remove("e").await.unwrap();
    assert_eq!(log.holding("held").await.unwrap(), ["c"]);
    log.close().await;

    let log = opened(folder.path());
    assert_eq!(log.holding("held").await.unwrap(), ["c"]);
    assert_eq!(log.holding("other").await.unwrap(), ["d"]);
}

/// The folder as a daemon that was killed leaves it, with what SQLite has not put into the files yet.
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

#[tokio::test]
async fn a_daemon_that_was_killed_knows_which_chats_hold_a_session() {
    let (folder, log) = new_log();
    log.chat("c").commit(runs_as("old")).await.unwrap();
    log.chat("d").commit(runs_as("held")).await.unwrap();
    log.chat("c").commit(runs_as("held")).await.unwrap();
    let left = killed(folder.path());

    let log = opened(left.path());
    assert_eq!(log.holding("held").await.unwrap(), ["c", "d"]);
    assert!(log.holding("old").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_copy_of_the_chats_has_what_was_said_last_and_names_a_chat_that_it_lacks() {
    let (folder, log) = new_log();
    for chat in ["c", "ruined"] {
        log.chat(chat).commit(runs_as("held")).await.unwrap();
    }
    log.close().await;
    let log = opened(folder.path());
    log.chat("c").commit(runs("1")).await.unwrap();
    fs::write(folder.path().join("chat-sessions/ruined.db"), "ruined").unwrap();

    let home = tempfile::tempdir().unwrap();
    let copy = home.path().join("chat-sessions");
    let failed = log.backup_to(copy.to_str().unwrap()).await.unwrap();
    assert!(
        matches!(&failed[..], [one] if one.starts_with("ruined.db: ")),
        "{failed:?}"
    );
    let copied = opened(home.path());
    assert_eq!(
        entries(&copied.chat("c")).await,
        entries(&log.chat("c")).await
    );
}
