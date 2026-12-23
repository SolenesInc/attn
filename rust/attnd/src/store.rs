mod notifications;
mod profiles;
mod sessions;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use attn_rt::bus::{self, Event};
use attn_rt::db::{self, DbError};
use attn_rt::files::Fs;
use attn_rt::{Database, clock, golang};
use rusqlite::{Connection, Transaction, params};
use serde::Serialize;

pub use notifications::Notification;
pub use profiles::{Desktop, Placed, Profile};
pub use sessions::{ExitScreen, LaunchStep, Session, SessionClose};

const SCHEMA_IMAGE: &[u8] = include_bytes!("../../../internal/store/schema.sqlite.gz");
const IMAGE_ID: &str = "00000000-0000-0000-0000-000000000000";
// Go's pool holds 16 connections for all its reads. Here 8 read under the lock and 8 without it.
const READERS: usize = 8;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TerminalBinding {
    pub session_id: String,
    pub terminal_id: String,
}

type BindingsHook = Box<dyn Fn(Vec<TerminalBinding>) + Send + Sync>;

pub struct Store {
    home: Arc<Database>,
    pub machine_id: String,
    pub machine_name: String,
    on_terminal_bindings: Arc<OnceLock<BindingsHook>>,
    profiles_seq: Arc<std::sync::atomic::AtomicI64>,
}

pub fn now() -> SystemTime {
    clock::process().wall()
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
            golang::sortable(now())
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
    let (profile, at) = (uuid::Uuid::new_v4().to_string(), golang::sortable(now()));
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

/// Appends facts in the transaction of the change they tell of. The caller announces them after the commit.
fn append_facts(tx: &Transaction, facts: &[Event]) -> rusqlite::Result<()> {
    bus::log::append(tx, facts, now()).map(|_| ())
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
        let home = Arc::new(home);
        Ok(Store {
            home,
            machine_id,
            machine_name,
            on_terminal_bindings: Default::default(),
            profiles_seq: Default::default(),
        })
    }

    pub fn home(&self) -> Arc<Database> {
        self.home.clone()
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
                move |tx| job(tx, &golang::sortable(now())),
                move |conn, _| announce(conn),
            )
            .await
    }

    pub async fn terminal_bindings(&self) -> Result<Vec<TerminalBinding>> {
        self.home.read(|tx| Ok(list_terminal_bindings(tx)?)).await
    }

    pub async fn close(&self) {
        self.home.close().await;
    }
}
