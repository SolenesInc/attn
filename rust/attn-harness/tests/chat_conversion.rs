//! How the chats of a chat log, which had them all in one SQL database, get to a session each.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use attn_harness::chatlog::{Batch, FILE_NAME, KeptRow, Log, is_storage_failure, rows_in_session};
use attn_rt::files::here;
use rusqlite::Connection;
use rusqlite::types::ValueRef;
use serde_json::Value;
use tempfile::TempDir;

/// Five chats that attn wrote to its chat log while it played recorded agents: one that waits for an answer in the middle of
/// a run, one with messages that wait behind a run, one that went back past a switch, one that no harness has, and one that
/// another harness took over.
const PLAYED: &str = include_str!("../testdata/chatlog-of-plays.sql");

const CHATS: [&str; 5] = [
    "answer-waits",
    "between-agents",
    "messages-wait",
    "other-agents",
    "went-back",
];

/// What goes to the session of a chat, by the table that has it. What a go-back left behind stays in the log.
const LIVE: [(&str, &str); 8] = [
    ("chat", "SELECT * FROM chat WHERE id = ?"),
    (
        "entry",
        "SELECT * FROM entry WHERE chat = ? AND aside = 0 AND id NOT LIKE 'back/%'",
    ),
    (
        "input",
        "SELECT * FROM input WHERE chat = ? AND NOT (state = 'stored' AND go_back <> '')",
    ),
    ("outbox", "SELECT * FROM outbox WHERE chat = ?"),
    ("waiting", "SELECT * FROM waiting WHERE chat = ?"),
    ("held", "SELECT * FROM held WHERE chat = ?"),
    ("harness_session", "SELECT * FROM harness_session WHERE chat = ?"),
    (
        "session_mark",
        "SELECT mark.* FROM session_mark mark JOIN entry ON entry.chat = mark.chat AND entry.seq = mark.entry
        WHERE mark.chat = ? AND entry.aside = 0 AND entry.id NOT LIKE 'back/%'",
    ),
];

type Tables = BTreeMap<String, Vec<String>>;

fn sorted(tables: impl IntoIterator<Item = (String, Vec<KeptRow>)>) -> Tables {
    let shown = |(table, rows): (String, Vec<KeptRow>)| {
        let rows = rows.into_iter().map(|row| Value::Object(row).to_string());
        let mut rows: Vec<String> = rows.collect();
        rows.sort();
        (table, rows)
    };
    let tables = tables.into_iter().filter(|(_, rows)| !rows.is_empty());
    tables.map(shown).collect()
}

fn in_log(db: &Connection, chat: &str) -> Tables {
    let rows = |sql: &str| {
        let mut query = db.prepare(sql).unwrap();
        let columns = query.column_names().map(String::from);
        let columns: Vec<String> = columns.collect();
        let rows = query.query_map([chat], |row| {
            let value = |name: &String| -> rusqlite::Result<Value> {
                Ok(match row.get_ref(&name[..])? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(number) => number.into(),
                    text => String::from_utf8(text.as_bytes()?.to_vec()).unwrap().into(),
                })
            };
            let named = columns.iter().map(|name| Ok((name.clone(), value(name)?)));
            named.collect::<rusqlite::Result<KeptRow>>()
        });
        rows.unwrap().map(Result::unwrap).collect()
    };
    sorted(LIVE.map(|(table, sql)| (table.to_string(), rows(sql))))
}

fn in_session(folder: &Path, chat: &str) -> Tables {
    let (folder, chat) = (folder.to_str().unwrap().to_string(), chat.to_string());
    let read = move || here(|fs| rows_in_session(fs, &folder, &chat));
    let rows = std::thread::spawn(read).join().unwrap().unwrap();
    sorted(rows.unwrap_or_default())
}

/// A home with the played chats in its chat log, and what each chat has to come to.
fn played() -> (TempDir, BTreeMap<&'static str, Tables>) {
    let home = tempfile::tempdir().unwrap();
    let db = Connection::open(home.path().join(FILE_NAME)).unwrap();
    db.execute_batch(PLAYED).unwrap();
    let chats = CHATS.map(|chat| (chat, in_log(&db, chat)));
    (home, chats.into())
}

fn opened(home: &Path, said: &Arc<Mutex<Vec<String>>>) -> Log {
    let said = said.clone();
    let logf = Arc::new(move |line| said.lock().unwrap().push(line));
    here(|fs| Log::open(fs, home.to_str().unwrap(), logf)).unwrap()
}

fn files(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).unwrap().map(Result::unwrap);
    let names = files.map(|file| file.file_name().into_string().unwrap());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

fn kept_logs(home: &Path) -> Vec<PathBuf> {
    let sessions = home.join("chat-sessions");
    let logs = files(&sessions).into_iter();
    let logs = logs.filter(|name| name.starts_with("chatlog.db.converted-"));
    logs.map(|name| sessions.join(name)).collect()
}

/// The names in the folder of the sessions, without those of the logs.
fn sessions(home: &Path) -> Vec<String> {
    let mut names = files(&home.join("chat-sessions"));
    names.retain(|name| !name.starts_with("chatlog"));
    names
}

fn kind(log: &Path, chat: &str) -> String {
    let db = Connection::open(log).unwrap();
    let sql = "SELECT kind FROM entry WHERE chat = ? AND seq = 1";
    db.query_row(sql, [chat], |row| row.get(0)).unwrap()
}

fn set_kind(log: &Path, chat: &str, kind: &str) {
    let db = Connection::open(log).unwrap();
    let sql = "UPDATE entry SET kind = ? WHERE chat = ? AND seq = 1";
    assert_eq!(db.execute(sql, [kind, chat]).unwrap(), 1);
}

async fn assert_refuses(log: &Log, chat: &str, why: &str) {
    let chat = log.chat(chat);
    let read = chat.head().await.unwrap_err();
    let written = chat.commit(Batch::default()).await.unwrap_err();
    for refused in [read, written] {
        assert!(is_storage_failure(&refused), "{refused}");
        assert!(refused.to_string().contains(why), "{refused}");
    }
}

fn assert_moved(home: &Path, chats: &BTreeMap<&str, Tables>) {
    for (chat, want) in chats {
        let got = in_session(home, chat);
        for (table, want) in want {
            assert_eq!(got.get(table), Some(want), "the {table} rows of {chat}");
        }
        assert!(got.keys().eq(want.keys()), "{chat} has {:?}", got.keys());
    }
    assert_eq!(sessions(home), CHATS.map(|chat| format!("{chat}.db")));
    assert_eq!(kept_logs(home).len(), 1);
    assert!(!home.join(FILE_NAME).exists());
}

#[tokio::test]
async fn every_live_row_of_a_chat_log_is_in_the_session_of_its_chat() {
    let (home, chats) = played();
    let of = |chat: &str, table: &str| chats[chat].get(table).map_or(0, Vec::len);
    assert!(of("answer-waits", "held") > 0 && of("answer-waits", "outbox") > 0);
    assert!(of("messages-wait", "waiting") > 0 && of("went-back", "session_mark") > 0);
    assert!(of("other-agents", "harness_session") > 0);

    let said = Arc::default();
    let log = opened(home.path(), &said);
    let went_back = log.chat("went-back").tree().await.unwrap();
    assert!(!went_back.is_empty());
    log.close().await;
    assert_moved(home.path(), &chats);
    let said = said.lock().unwrap();
    let left_out = said.iter().find(|line| line.contains("went-back"));
    assert!(
        left_out.is_some_and(|line| line.ends_with("; 13 rows of a go-back left out")),
        "{said:?}"
    );
    let logs = kept_logs(home.path());
    let db = Connection::open(&logs[0]).unwrap();
    let kept = CHATS.map(|chat| (chat, in_log(&db, chat)));
    assert_eq!(BTreeMap::from(kept), chats, "the log is a backup");
}

#[tokio::test]
async fn what_an_agent_saved_goes_to_the_session_as_it_was() {
    let (home, _) = played();
    let saved =
        r#"{ "balance_paid": 0.10, "of_a_newer_build": {"b":1, "a":[ ]}, "balance_paid":0.1 }"#;
    let db = Connection::open(home.path().join(FILE_NAME)).unwrap();
    let save = "UPDATE chat SET journal_state = ? WHERE id = 'answer-waits'";
    assert_eq!(db.execute(save, [saved]).unwrap(), 1);
    drop(db);
    opened(home.path(), &Arc::default()).close().await;
    let chat = in_session(home.path(), "answer-waits")
        .remove("chat")
        .unwrap();
    let chat: Value = serde_json::from_str(&chat[0]).unwrap();
    assert_eq!(chat["journal_state"], saved);
}

const HOME: &str = "ATTN_TEST_HOME_TO_CONVERT";

#[test]
fn a_conversion_that_is_cut_off_after_every_chat_ends_with_the_same_sessions() {
    if let Ok(home) = std::env::var(HOME) {
        drop(opened(Path::new(&home), &Arc::default()));
        return;
    }
    let (home, chats) = played();
    let converts_until = |point: &str| {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args([
            "a_conversion_that_is_cut_off_after_every_chat_ends_with_the_same_sessions",
            "--exact",
        ]);
        child.env(HOME, home.path()).env("ATTN_CRASH_AT", point);
        child.output().unwrap().status.success()
    };
    let sessions = || {
        let files = files(&home.path().join("chat-sessions")).into_iter();
        files.filter(|name| name.ends_with(".db")).count()
    };
    for converted in 0..CHATS.len() {
        assert!(!converts_until("chat-converting"));
        assert_eq!(sessions(), converted);
        assert!(!converts_until("chat-converted"));
        assert_eq!(sessions(), converted + 1);
    }
    assert!(home.path().join(FILE_NAME).exists());
    assert!(converts_until("nowhere"));
    assert_moved(home.path(), &chats);
}

#[tokio::test]
async fn a_chat_that_cannot_be_read_says_why_and_moves_once_it_can() {
    let (home, chats) = played();
    let live = home.path().join(FILE_NAME);
    let was = kind(&live, "messages-wait");
    set_kind(&live, "messages-wait", "no such kind");
    set_kind(&live, "other-agents", "no such kind");

    let said = Arc::default();
    let log = opened(home.path(), &said);
    assert_refuses(&log, "messages-wait", "no such kind").await;
    let named = |chat: &str| {
        let said = said.lock().unwrap();
        said.iter()
            .any(|line| line.starts_with(&format!("chat {chat}: not moved")))
    };
    assert!(named("messages-wait") && named("other-agents"));
    assert!(log.chat("answer-waits").head().await.unwrap().position > 0);
    log.remove("answer-waits").await.unwrap();
    log.remove("other-agents").await.unwrap();
    let backup = tempfile::tempdir().unwrap();
    let copy = backup.path().join("chat-sessions");
    let failed = log.backup_to(copy.to_str().unwrap()).await.unwrap();
    assert!(failed.is_empty(), "{failed:?}");
    log.close().await;

    for home in [home.path(), backup.path()] {
        set_kind(&kept_logs(home)[0], "messages-wait", &was);
        let log = opened(home, &Arc::default());
        assert!(log.chat("messages-wait").head().await.unwrap().position > 0);
        log.close().await;
        assert_eq!(in_session(home, "messages-wait"), chats["messages-wait"]);
        assert_eq!(
            sessions(home),
            ["between-agents.db", "messages-wait.db", "went-back.db"],
            "a chat that was removed came back"
        );
    }
}

#[tokio::test]
async fn a_chat_that_stayed_in_its_log_is_still_there_once_another_log_was_moved() {
    let (home, chats) = played();
    let live = home.path().join(FILE_NAME);
    let first = "messages-wait";
    let was = kind(&live, first);
    set_kind(&live, first, "no such kind");
    opened(home.path(), &Arc::default()).close().await;

    let second = "of-an-older-attn";
    let db = Connection::open(&live).unwrap();
    db.execute_batch(PLAYED).unwrap();
    for (chat, table) in [("id", "chat"), ("chat", "entry"), ("chat", "input")] {
        let rows = format!("DELETE FROM {table} WHERE {chat} <> '{first}'");
        let name = format!("UPDATE {table} SET {chat} = '{second}'");
        db.execute_batch(&format!("{rows}; {name}")).unwrap();
    }
    drop(db);
    set_kind(&live, second, "no such kind either");
    let log = opened(home.path(), &Arc::default());
    assert_refuses(&log, first, "no such kind").await;
    assert_refuses(&log, second, "no such kind either").await;
    log.close().await;
    let logs = kept_logs(home.path());
    assert!(logs.len() == 2 && !live.exists(), "{logs:?}");

    let away = home.path().join("away");
    fs::rename(&logs[0], &away).unwrap();
    let log = opened(home.path(), &Arc::default());
    assert_refuses(&log, first, "cannot be read").await;
    log.close().await;
    fs::rename(&away, &logs[0]).unwrap();

    set_kind(&logs[0], first, &was);
    set_kind(&logs[1], second, &was);
    opened(home.path(), &Arc::default()).close().await;
    assert_eq!(in_session(home.path(), first), chats[first]);
    assert!(!in_session(home.path(), second).is_empty());
}

/// Every row of the database, and what made its tables.
fn whole(log: &Path) -> Vec<String> {
    let db = Connection::open(log).unwrap();
    let rows = |sql: &str| -> Vec<String> {
        let mut query = db.prepare(sql).unwrap();
        let columns = query.column_count();
        let rows = query.query_map([], |row| {
            let values = (0..columns).map(|column| Ok(format!("{:?}", row.get_ref(column)?)));
            values.collect::<rusqlite::Result<Vec<_>>>()
        });
        rows.unwrap().map(|row| row.unwrap().join(" ")).collect()
    };
    let mut query = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables = query.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let mut whole = rows("SELECT name, sql FROM sqlite_master ORDER BY name");
    for table in tables {
        whole.extend(rows(&format!("SELECT * FROM {}", table.unwrap())));
    }
    whole
}

#[tokio::test]
async fn an_older_attn_gets_its_chat_log_back_as_it_left_it() {
    let (home, _) = played();
    let live = home.path().join(FILE_NAME);
    let db = Connection::open(&live).unwrap();
    db.execute_batch(
        "DROP TABLE session_mark; DROP TABLE aside_session;
        ALTER TABLE entry DROP COLUMN aside;
        ALTER TABLE input DROP COLUMN go_back;
        ALTER TABLE chat DROP COLUMN open_from;
        ALTER TABLE chat DROP COLUMN turned_at;
        DELETE FROM schema_migrations WHERE version >= 1798300854931243;",
    )
    .unwrap();
    drop(db);
    let wrote = whole(&live);
    opened(home.path(), &Arc::default()).close().await;
    assert_eq!(
        sessions(home.path()),
        CHATS.map(|chat| format!("{chat}.db"))
    );
    assert_eq!(whole(&kept_logs(home.path())[0]), wrote);
}
