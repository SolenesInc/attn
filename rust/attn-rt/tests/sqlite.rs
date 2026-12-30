#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;

use attn_rt::db::{self, DbError};
use attn_rt::{Database, files};
use rusqlite::StatementStatus;

const GO: &str = include_str!("../testdata/sqlite.json");

fn home_setting(key: &str) -> Result<bool, String> {
    match key {
        "theme" => Ok(true),
        "pty_backend" => Ok(false),
        _ => Err(format!("no class for {key}")),
    }
}

#[test]
fn a_connection_reads_back_every_setting_as_go_opens_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("home.db");
    let conn = files::here(|fs| db::connect(fs, &path, home_setting)).unwrap();
    let go: BTreeMap<String, String> = serde_json::from_str(GO).unwrap();
    let rust: BTreeMap<String, String> = go
        .keys()
        .map(|setting| {
            let value: rusqlite::types::Value = conn
                .query_row(&format!("PRAGMA {setting}"), [], |row| row.get(0))
                .unwrap();
            let value = match value {
                rusqlite::types::Value::Integer(n) => n.to_string(),
                rusqlite::types::Value::Text(text) => text,
                other => format!("{other:?}"),
            };
            (setting.clone(), value)
        })
        .collect();
    assert_eq!(rust, go);
}

const COPIED: &str = "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, copied_from TEXT NOT NULL DEFAULT '');
CREATE TABLE outbox (key TEXT);
CREATE TRIGGER copied_setting_insert BEFORE INSERT ON settings WHEN NEW.copied_from != '' BEGIN
  SELECT attn_require_copy_applier('settings', NEW.key);
END;
CREATE TRIGGER home_setting_insert AFTER INSERT ON settings WHEN NEW.copied_from = '' AND attn_home_setting(NEW.key) BEGIN
  INSERT INTO outbox VALUES (NEW.key);
END;";

async fn database(dir: &tempfile::TempDir) -> Database {
    let path = dir.path().join("home.db");
    let db = files::here(|fs| Database::open(fs, &path, 1, home_setting)).unwrap();
    db.write(|tx| Ok::<_, DbError>(tx.execute_batch(COPIED)?))
        .await
        .unwrap();
    db
}

fn insert(
    key: &'static str,
    copied_from: &'static str,
) -> impl FnOnce(&rusqlite::Transaction) -> Result<(), DbError> {
    move |tx| {
        tx.execute(
            "INSERT INTO settings (key, value, copied_from) VALUES (?, 'x', ?)",
            [key, copied_from],
        )?;
        Ok(())
    }
}

#[test]
fn a_cached_join_runs_again_without_being_prepared_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("home.db");
    let conn = files::here(|fs| db::connect(fs, &path, home_setting)).unwrap();
    conn.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY);
         CREATE TABLE session_runtime (session_id TEXT PRIMARY KEY, state TEXT);",
    )
    .unwrap();
    let query = "SELECT r.state FROM sessions s
        LEFT JOIN session_runtime r ON r.session_id = s.id WHERE s.id = ?";
    for id in ["one", "another"] {
        let mut statement = conn.prepare_cached(query).unwrap();
        assert!(!statement.exists([id]).unwrap());
    }
    let statement = conn.prepare_cached(query).unwrap();
    assert_eq!(statement.get_status(StatementStatus::RePrepare), 0);
}

#[test]
fn sqlite_is_built_as_go_builds_it() {
    let built_with = |option: &CStr| {
        // SAFETY: the option is a C string that outlives the call.
        unsafe { rusqlite::ffi::sqlite3_compileoption_used(option.as_ptr()) != 0 }
    };
    assert!(built_with(c"DEFAULT_MEMSTATUS=0"));
    assert!(!built_with(c"ENABLE_STAT4"));
}

#[tokio::test]
async fn only_a_connection_that_writes_copies_may_change_a_copied_row() {
    let dir = tempfile::tempdir().unwrap();
    let db = database(&dir).await;
    let refused = db.write(insert("theme", "machine-2")).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "cannot write copied settings row theme"
    );
    let path = dir.path().join("home.db");
    let mut copying =
        files::here(|fs| db::connect_writing_copies(fs, &path, home_setting)).unwrap();
    let tx = copying.transaction().unwrap();
    insert("theme", "machine-2")(&tx).unwrap();
    tx.commit().unwrap();
    let refused = db.write(insert("font", "machine-2")).await.unwrap_err();
    assert_eq!(refused.to_string(), "cannot write copied settings row font");
}

#[tokio::test]
async fn a_trigger_asks_the_class_of_a_setting_on_every_connection() {
    let dir = tempfile::tempdir().unwrap();
    let db = database(&dir).await;
    db.write(insert("theme", "")).await.unwrap();
    db.write(insert("pty_backend", "")).await.unwrap();
    let refused = db.write(insert("unknown", "")).await.unwrap_err();
    assert_eq!(refused.to_string(), "no class for unknown");
    let outbox: Vec<String> = db
        .read(|tx| {
            let mut keys = tx.prepare("SELECT key FROM outbox")?;
            let keys = keys
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok::<_, DbError>(keys)
        })
        .await
        .unwrap();
    assert_eq!(outbox, ["theme"]);
    let classes = |tx: &rusqlite::Transaction| {
        Ok::<(bool, bool), DbError>(tx.query_row(
            "SELECT attn_home_setting('theme'), attn_home_setting('pty_backend')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    };
    assert_eq!(db.read(classes).await.unwrap(), (true, false));
    assert_eq!(db.snapshot(classes).await.unwrap(), (true, false));
}

/// What runs alone goes on until every thread of the database has closed its file, which only a close that waits for it
/// can still be there to see.
#[tokio::test]
async fn a_close_waits_for_what_runs_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("home.db");
    let db = files::here(|fs| Database::open(fs, &path, 2, home_setting)).unwrap();
    let (started, has_started) = tokio::sync::oneshot::channel();
    let (gives_up, given_up) = std::sync::mpsc::channel::<()>();
    let ended = Arc::new(AtomicBool::new(false));
    let ends = ended.clone();
    let work = db.alone(move |fs| {
        started.send(()).unwrap();
        let conn = db::connect(fs, &path, home_setting)?;
        while conn.pragma_update(None, "journal_mode", "DELETE").is_err() {
            if given_up.try_recv() == Err(TryRecvError::Disconnected) {
                return Ok(());
            }
        }
        ends.store(true, Ordering::Release);
        Ok::<_, DbError>(())
    });
    let close = async {
        has_started.await.unwrap();
        db.close().await;
        assert!(ended.load(Ordering::Acquire));
    };
    let (done, ()) = tokio::join!(work, close);
    done.unwrap();
    drop(gives_up);
}
