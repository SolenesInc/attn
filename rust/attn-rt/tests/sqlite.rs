#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;

use attn_rt::db::{self, DbError};
use attn_rt::{Database, files};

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
