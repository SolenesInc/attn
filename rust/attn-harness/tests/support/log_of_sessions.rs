//! Reads the chats that a log keeps in sessions, for tests that ask a chat log in SQL.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use attn_harness::chatlog::{KeptRow, rows_in_session};
use attn_rt::files::here;
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, params_from_iter};
use serde_json::Value;

/// A chat log without chats.
static EMPTY: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let migrations = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/chatlog/migrations");
    let files = fs::read_dir(migrations).unwrap();
    let mut files: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
    files.sort();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("empty.db");
    let db = throwaway(&path);
    db.execute_batch("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY)")
        .unwrap();
    for file in files {
        db.execute_batch(&fs::read_to_string(&file).unwrap())
            .unwrap();
        let name = file.file_name().unwrap().to_str().unwrap();
        let version = name.split('_').next().unwrap();
        db.execute("INSERT INTO schema_migrations VALUES (?)", [version])
            .unwrap();
    }
    db.execute_batch(
        "CREATE TABLE branch (
            chat TEXT, id INTEGER, live INTEGER, \"from\" INTEGER, place INTEGER, row INTEGER, harness TEXT,
            session TEXT, open_from INTEGER, copy TEXT, is_gone INTEGER
        )",
    )
    .unwrap();
    drop(db);
    fs::read(path).unwrap()
});

/// A database that nobody needs after a crash, so no write to it waits for the disk.
fn throwaway(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF")
        .unwrap();
    db
}

fn insert(db: &Connection, table: &str, row: &KeptRow) {
    let names: Vec<&str> = row.keys().map(|name| &name[..]).collect();
    let places = vec!["?"; names.len()].join(", ");
    let sql = format!(
        "INSERT INTO {table} ({}) VALUES ({places})",
        names
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let is_blob = |name: &str| {
        let kind = "SELECT type = 'BLOB' FROM pragma_table_info(?) WHERE name = ?";
        let kind = db.query_row(kind, [table, name], |row| row.get(0));
        kind.unwrap_or_else(|err| panic!("the column {name} of {table}: {err}"))
    };
    let values = row.iter().map(|(name, value)| match value {
        Value::Null => Sql::Null,
        Value::Number(number) => Sql::Integer(number.as_i64().unwrap()),
        Value::String(text) if is_blob(name) => Sql::Blob(text.clone().into_bytes()),
        Value::String(text) => Sql::Text(text.clone()),
        other => panic!("{table}.{name} holds {other}"),
    });
    db.execute(&sql, params_from_iter(values)).unwrap();
}

/// Writes a chat log with what the sessions in the folder hold to `copy`. False when there are no sessions.
pub fn log_of_sessions(folder: &Path, copy: &Path) -> bool {
    let Ok(sessions) = fs::read_dir(folder.join("chat-sessions")) else {
        return false;
    };
    let sessions = sessions.map(|file| file.unwrap().path());
    let sessions: Vec<PathBuf> = sessions
        .filter(|file| file.extension().is_some_and(|kind| kind == "db"))
        .collect();
    fs::write(copy, &*EMPTY).unwrap();
    let mut db = throwaway(copy);
    let tx = db.transaction().unwrap();
    for session in sessions {
        let chat = session.file_stem().unwrap().to_str().unwrap().to_string();
        let folder = folder.to_str().unwrap().to_string();
        let read = move || here(|fs| rows_in_session(fs, &folder, &chat));
        let rows = std::thread::spawn(read).join().unwrap().unwrap();
        for (table, rows) in rows.unwrap() {
            rows.iter().for_each(|row| insert(&tx, &table, row));
        }
    }
    tx.commit().unwrap();
    true
}
