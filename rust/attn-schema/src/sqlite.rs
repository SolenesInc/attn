//! Go's internal/store/sqlite.go without its migrations (`migrations/legacy.rs`): how a database is opened.

use std::path::{Path, PathBuf};

use attn_foundation::setting::{self, Class};
use attn_rt::db;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::error::{Context, Error, Result};
use crate::migrations::{self, check_schema};
use crate::{scan, schema_image};

/// The path that stands for a database in memory.
pub const MEMORY: &str = ":memory:";

/// What `attn_home_setting` answers on every connection.
pub fn home_setting(key: &str) -> std::result::Result<bool, String> {
    Ok(setting::class_of(key) == Class::Home)
}

pub(crate) fn in_memory(path: &Path) -> bool {
    path.as_os_str() == MEMORY
}

pub(crate) fn parent(path: &Path) -> PathBuf {
    PathBuf::from(filepath::dir(&path.to_string_lossy()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SchemaUpgrade {
    pub database_path: PathBuf,
    pub from: i64,
    pub to: i64,
    pub backup_path: String,
}

impl SchemaUpgrade {
    pub(crate) fn of(path: &Path) -> SchemaUpgrade {
        SchemaUpgrade {
            database_path: path.to_path_buf(),
            to: migrations::latest_schema_version(),
            ..SchemaUpgrade::default()
        }
    }
}

/// A connection with the settings and functions that every connection of attn has.
pub fn connect(fs: &Fs, path: &Path) -> Result<Connection> {
    Ok(db::connect(fs, path, home_setting)?)
}

/// Go's openSQLite: a database that this build may write.
pub fn open_sqlite(fs: &Fs, path: &Path) -> Result<Connection> {
    check_schema(fs, path)?;
    if !in_memory(path) {
        make_dir(fs, &parent(path))?;
    }
    connect(fs, path)
}

/// Go's os.MkdirAll, with its error.
pub(crate) fn make_dir(fs: &Fs, dir: &Path) -> Result<()> {
    filepath::mkdir_all(fs, &dir.to_string_lossy(), 0o700)
        .map_err(|err| Error::new(err.to_string()))
}

pub fn hostname() -> String {
    let mut name = [0u8; 256];
    let named = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } == 0;
    std::ffi::CStr::from_bytes_until_nul(&name)
        .ok()
        .filter(|_| named)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Go's shortHostname: the hostname up to its first dot.
pub fn short_hostname() -> String {
    let name = hostname();
    name.split('.').next().unwrap_or_default().to_string()
}

/// Closes a database as Go does, with a checkpoint of its own, before its file is moved.
pub fn close(fs: &Fs, conn: Connection, path: &Path) -> Result<()> {
    conn.close().map_err(|(_, err)| err)?;
    if in_memory(path) {
        return Ok(());
    }
    checkpoint(fs, path)
}

/// One transaction as Go's DSN begins every one: the write lock from the start.
pub fn begin(conn: &Connection) -> Result<Transaction<'_>> {
    Ok(Transaction::new_unchecked(
        conn,
        TransactionBehavior::Immediate,
    )?)
}

/// Go's sqliteConnector.checkpoint, for whoever has closed every connection of a database: an interrupted connection can
/// silently skip SQLite's own.
pub fn checkpoint(fs: &Fs, path: &Path) -> Result<()> {
    let conn = connect(fs, path)?;
    let (busy, frames, checkpointed) =
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
    if busy != 0 {
        return Err(Error::new(format!(
            "checkpoint {}: busy={busy}, WAL frames={frames}, checkpointed={checkpointed}",
            path.display()
        )));
    }
    conn.close().map_err(|(_, err)| err)?;
    Ok(())
}

/// Go's openUpgradedDB.
pub fn open_upgraded_db(
    fs: &Fs,
    path: &Path,
) -> std::result::Result<Connection, (SchemaUpgrade, Error)> {
    let mut upgrade = SchemaUpgrade::of(path);
    let opened = (|| {
        let mut conn = open_sqlite(fs, path)?;
        if is_empty_database(&conn)? {
            schema_image::copy_migrated_schema(fs, &mut conn)?;
        }
        migrations::upgrade_schema(fs, &conn, path, &mut upgrade)?;
        Ok(conn)
    })();
    opened.map_err(|err| (upgrade, err))
}

pub fn is_empty_database(conn: &Connection) -> Result<bool> {
    let sql = "SELECT count(*) FROM sqlite_master";
    Ok(scan::one_row(conn, sql, [], |row| scan::int(row, 0))? == 0)
}

pub fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
        [table],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

/// Go's columnExists and dbColumnExists.
pub fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(table_columns(conn, table)?
        .iter()
        .any(|found| found == column))
}

pub(crate) fn object_exists(conn: &Connection, name: &str) -> Result<bool> {
    let sql = "SELECT count(*) FROM sqlite_master WHERE name = ?";
    Ok(scan::one_row(conn, sql, [name], |row| scan::int(row, 0))? > 0)
}

pub(crate) fn add_missing_column(
    conn: &Connection,
    table: &str,
    column: &str,
    add: &str,
) -> Result<()> {
    if column_exists(conn, table, column)? {
        return Ok(());
    }
    Ok(conn.execute_batch(add)?)
}

/// Go's dbTableColumns: none for a table that does not exist.
pub fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut statement = conn.prepare("SELECT name FROM pragma_table_info(?) ORDER BY cid")?;
    let mut rows = statement.query([table])?;
    let mut columns = Vec::new();
    while let Some(row) = rows.next()? {
        columns.push(scan::text(row, 0)?.into_string());
    }
    Ok(columns)
}

const LEGACY_UNVERSIONED_SCHEMA_VERSION: i64 = 10;

pub(crate) fn legacy_schema_version(conn: &Connection, recorded: i64) -> Result<i64> {
    if recorded > 0 {
        return Ok(recorded);
    }
    Ok(if column_exists(conn, "prs", "head_sha")? {
        LEGACY_UNVERSIONED_SCHEMA_VERSION
    } else {
        0
    })
}

pub(crate) fn record_legacy_schema_versions(
    conn: &Connection,
    recorded: i64,
    legacy: i64,
) -> Result<()> {
    for version in recorded + 1..=legacy {
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?, datetime('now'))",
            [version],
        )
        .context(|| format!("recording legacy schema version {version}"))?;
    }
    Ok(())
}

/// Go's GetSchemaVersion.
pub fn schema_version(conn: &Connection) -> Result<i64> {
    let mut statement = conn.prepare("SELECT COALESCE(MAX(version), 0) FROM schema_migrations")?;
    let mut rows = statement.query([])?;
    let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    scan::int(row, 0)
}
