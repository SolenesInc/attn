mod notifications;
mod profiles;
mod sessions;

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use attn_rt::bus::{self, Event};
use attn_rt::db::DbError;
use attn_rt::files::Fs;
use attn_rt::{Database, clock, golang};

use attn_schema::storage_split::HOME_FILE_NAME;
use attn_schema::{Error, OpenFailure, SchemaUpgrade, machine_db, open_upgraded_store};
use rusqlite::{Connection, Transaction};
use serde::Serialize;

pub use notifications::Notification;
pub use profiles::{Desktop, LaunchPlace, Placed, Profile};
pub use sessions::{ExitScreen, LaunchStep, Session, SessionClose, SessionProfile};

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
    /// Go's Open: a folder's databases as this build's migrations leave them, with what was done to its home.db. A
    /// refusal carries the upgrade that was under way, which the failure marker names.
    pub fn open(fs: &Fs, dir: &Path) -> std::result::Result<(Store, SchemaUpgrade), OpenFailure> {
        let path = dir.join(HOME_FILE_NAME);
        let opened = open_upgraded_store(fs, &path)?;
        let upgrade = opened.upgrade.clone();
        let opened = machine_db::read_identity(&opened.machine).and_then(|own| {
            let own = own.ok_or_else(|| Error::new("machine.db names no machine"))?;
            let home = Database::open(fs, &path, READERS, attn_schema::sqlite::home_setting)
                .map_err(Error::new)?;
            Ok((own, home))
        });
        match opened {
            Ok((own, home)) => Ok((
                Store {
                    home: Arc::new(home),
                    machine_id: own.id.into_string(),
                    machine_name: own.name.into_string(),
                    on_terminal_bindings: Default::default(),
                    profiles_seq: Default::default(),
                },
                upgrade,
            )),
            Err(error) => Err(OpenFailure { upgrade, error }),
        }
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
}
