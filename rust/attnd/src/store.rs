mod profiles;
mod sessions;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use attn_rt::db::{self, DbError};
use attn_rt::files::Fs;
use attn_rt::{Database, clock, golang};
use rusqlite::{Connection, Transaction, params};
use serde::Serialize;
use serde_json::Value;

pub use profiles::{Desktop, Placed, Profile};
pub use sessions::{ExitScreen, LaunchStep, Session, SessionClose};

const SCHEMA_IMAGE: &[u8] = include_bytes!("../../../internal/store/schema.sqlite.gz");
const IMAGE_ID: &str = "00000000-0000-0000-0000-000000000000";
// The paper rule asks for 2 to 4 readers. Not measured: the slice reads in short bursts, so 2.
const READERS: usize = 2;

#[derive(Debug, Clone)]
pub enum StoreError {
    Db(String),
    NotFound(String),
    Refused(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Db(text) | StoreError::NotFound(text) | StoreError::Refused(text) => {
                f.write_str(text)
            }
        }
    }
}

impl std::error::Error for StoreError {}

impl From<DbError> for StoreError {
    fn from(err: DbError) -> StoreError {
        StoreError::Db(err.to_string())
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> StoreError {
        StoreError::Db(err.to_string())
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, Clone, Default)]
pub struct BusEvent {
    pub seq: i64,
    pub name: String,
    pub subject: String,
    pub payload: String,
}

impl BusEvent {
    pub fn new(name: &str, subject: &str) -> BusEvent {
        BusEvent {
            name: name.into(),
            subject: subject.into(),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TerminalBinding {
    pub session_id: String,
    pub terminal_id: String,
}

type BindingsHook = Box<dyn Fn(Vec<TerminalBinding>) + Send + Sync>;

pub struct Store {
    home: Database,
    pub machine_id: String,
    pub machine_name: String,
    on_terminal_bindings: std::sync::Arc<OnceLock<BindingsHook>>,
    profiles_seq: std::sync::Arc<std::sync::atomic::AtomicI64>,
}

pub fn now() -> SystemTime {
    clock::process().wall()
}

/// Fixed width, so text order is time order, as Go's sortableTimeFormat.
fn sortable(at: SystemTime) -> String {
    let nanos = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or(0);
    let seconds = golang::rfc3339(at);
    format!("{}.{nanos:09}Z", seconds.trim_end_matches('Z'))
}

fn hostname() -> String {
    let mut name = [0u8; 256];
    let named = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } == 0;
    let name = std::ffi::CStr::from_bytes_until_nul(&name)
        .ok()
        .filter(|_| named)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.split('.').next().unwrap_or_default().to_string()
}

fn machine_identity(fs: &Fs, dir: &Path) -> Result<(String, String)> {
    let conn = db::connect(fs, &dir.join("machine.db"))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS machine_identity (singleton INTEGER PRIMARY KEY CHECK (singleton = 1), id TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', added_at TEXT NOT NULL DEFAULT '');
         INSERT OR IGNORE INTO schema_migrations VALUES (1, datetime('now'));",
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO machine_identity VALUES (1, ?, ?, ?)",
        params![
            uuid::Uuid::new_v4().to_string(),
            hostname(),
            sortable(now())
        ],
    )?;
    Ok(
        conn.query_row("SELECT id, name FROM machine_identity", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?,
    )
}

/// Writes the migrated schema image with this machine's ids in place of the image's zero ids, then renames it into
/// place, so a crash leaves either no database or a whole one.
fn copy_migrated_schema_with_identity(
    fs: &Fs,
    path: &Path,
    machine_id: &str,
    machine_name: &str,
) -> Result<()> {
    let failed = |err: std::io::Error| StoreError::Db(format!("create {}: {err}", path.display()));
    let mut image = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(SCHEMA_IMAGE), &mut image)
        .map_err(failed)?;
    let staged = PathBuf::from(format!("{}.new", path.display()));
    fs.write(&staged, image).map_err(failed)?;
    let mut conn = db::connect(fs, &staged)?;
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    let tx = conn.transaction()?;
    let (profile, at) = (uuid::Uuid::new_v4().to_string(), sortable(now()));
    tx.execute("UPDATE profiles SET id = replace(id, ?1, ?2), current_desktop_id = replace(current_desktop_id, ?1, ?2), created_at = ?3", params![IMAGE_ID, profile, at])?;
    tx.execute("UPDATE desktops SET id = replace(id, ?1, ?2), profile_id = replace(profile_id, ?1, ?2), created_at = ?3, updated_at = ?3", params![IMAGE_ID, profile, at])?;
    tx.execute(
        "UPDATE profile_migration SET imported_groups = replace(imported_groups, ?1, ?2)",
        params![IMAGE_ID, profile],
    )?;
    tx.execute(
        "UPDATE machines SET id = ?1, name = ?2, added_at = ?3 WHERE transport = 'self'",
        params![machine_id, machine_name, at],
    )?;
    tx.commit()?;
    conn.close().map_err(|(_, err)| err)?;
    fs.rename(&staged, path).map_err(failed)
}

fn append_bus_event(tx: &Transaction, event: &BusEvent, at: SystemTime) -> Result<i64> {
    tx.prepare_cached("INSERT INTO bus_events (name, subject, payload, source, created_at) VALUES (?, ?, ?, '', ?)")?.execute(params![event.name, event.subject, event.payload, golang::rfc3339(at)])?;
    Ok(tx.last_insert_rowid())
}

fn append_bus_events(tx: &Transaction, events: &[BusEvent]) -> Result<Vec<i64>> {
    let at = now();
    events
        .iter()
        .map(|event| append_bus_event(tx, event, at))
        .collect()
}

fn list_terminal_bindings(conn: &Connection) -> rusqlite::Result<Vec<TerminalBinding>> {
    let mut rows = conn.prepare_cached(
        "SELECT b.terminal_id, b.session_id FROM terminal_bindings b LEFT JOIN desktop_panes p ON p.runtime_id = b.terminal_id
         ORDER BY COALESCE(p.created_at, ''), COALESCE(p.pane_id, ''), b.terminal_id",
    )?;

    rows.query_map([], |row| {
        Ok(TerminalBinding {
            terminal_id: row.get(0)?,
            session_id: row.get(1)?,
        })
    })?
    .collect()
}

impl Store {
    pub fn open(fs: &Fs, dir: &Path) -> Result<Store> {
        let (machine_id, machine_name) = machine_identity(fs, dir)?;
        let path = dir.join("home.db");
        if fs.metadata(&path).is_err() {
            copy_migrated_schema_with_identity(fs, &path, &machine_id, &machine_name)?;
        }
        let home = Database::open(fs, &path, READERS).map_err(StoreError::Db)?;
        Ok(Store {
            home,
            machine_id,
            machine_name,
            on_terminal_bindings: Default::default(),
            profiles_seq: Default::default(),
        })
    }

    /// The hook runs on the writer thread, in commit order: it may only touch memory.
    pub fn on_terminal_bindings(&self, hook: BindingsHook) {
        let _ = self.on_terminal_bindings.set(hook);
    }

    /// Go's announceTerminalBindingsLocked: after the commit, before the next write.
    fn announce_terminal_bindings(&self) -> impl FnOnce(&Connection) + Send + 'static {
        let hook = self.on_terminal_bindings.clone();
        move |conn| {
            if let (Some(hook), Ok(bindings)) = (hook.get(), list_terminal_bindings(conn)) {
                hook(bindings);
            }
        }
    }

    async fn profiles_tx<T: Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction, &str) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let announce = self.announce_terminal_bindings();
        self.home
            .write_then(
                move |tx| job(tx, &sortable(now())),
                move |conn, _| announce(conn),
            )
            .await
    }

    pub async fn terminal_bindings(&self) -> Result<Vec<TerminalBinding>> {
        self.home.read(|tx| Ok(list_terminal_bindings(tx)?)).await
    }

    pub async fn append(&self, events: Vec<BusEvent>) -> Result<Vec<i64>> {
        self.home
            .write(move |tx| append_bus_events(tx, &events))
            .await
    }

    pub async fn since(&self, cursor: i64, limit: usize) -> Result<Vec<BusEvent>> {
        self.home
            .read(move |tx| {
                let mut rows = tx.prepare_cached("SELECT seq, name, subject, payload FROM bus_events WHERE seq > ? ORDER BY seq LIMIT ?")?;
                let events = rows.query_map(params![cursor, limit as i64], |row| Ok(BusEvent { seq: row.get(0)?, name: row.get(1)?, subject: row.get(2)?, payload: row.get(3)? }))?.collect::<rusqlite::Result<_>>()?;
                Ok(events)
            })
            .await
    }

    pub async fn bounds(&self) -> Result<(i64, i64)> {
        self.home.read(|tx| Ok(tx.query_row("SELECT COALESCE(MIN(seq), 0), COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'bus_events'), 0) FROM bus_events", [], |row| Ok((row.get(0)?, row.get(1)?)))?)).await
    }

    pub async fn bus_rows(&self) -> Result<(Value, i64, i64)> {
        self.home
            .read(|tx| {
                let mut rows = tx.prepare("SELECT name, COUNT(*), SUM(LENGTH(name) + LENGTH(subject) + LENGTH(payload)), COUNT(DISTINCT subject) FROM bus_events GROUP BY name ORDER BY COUNT(*) DESC, name")?;
                let (mut count, mut bytes, mut producers) = (0, 0, Vec::new());
                let mut found = rows.query([])?;
                while let Some(row) = found.next()? {
                    let (name, events, size, subjects): (String, i64, i64, i64) = (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
                    count += events;
                    bytes += size;
                    producers.push(serde_json::json!({"name": name, "events": events, "bytes": size, "subjects": subjects}));
                }
                Ok((Value::Array(producers), count, bytes))
            })
            .await
    }

    pub async fn close(&self) {
        self.home.close().await;
    }
}
