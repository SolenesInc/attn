//! Go's internal/store/migrations.go: which migrations a database has, which it lacks, and how it gets them.

mod legacy;
mod timestamped;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use attn_rt::db;
use attn_rt::files::{self, Fs};
use rusqlite::{Connection, OpenFlags};

use crate::error::{Context, Error, Result, path_error};
use crate::sqlite::{self, SchemaUpgrade, begin, in_memory};
use crate::{backup, machine_db, scan, schema_image, storage_split};

pub const LAST_LEGACY_VERSION: i64 = 171;

/// The tables that the storage split moved from home.db to machine.db.
pub(crate) const LEGACY_MACHINE_TABLES: &[&str] = &[
    "worktrees",
    "monitored_worktree_repositories",
    "forgotten_worktree_pins",
    "repo_integration_branches",
    "repo_merged_branches",
    "worktree_sweep_log",
    "saved_checkouts",
    "adapter_terminals",
    "supervised_parks",
];

const SQL_MIGRATIONS: &[(i64, &str, &str)] =
    include!(concat!(env!("OUT_DIR"), "/sql_migrations.rs"));

#[derive(Clone, Copy)]
pub enum Body {
    Sql(&'static str),
    Code(fn(&Connection) -> Result<()>),
    Unconverted,
}

#[derive(Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub desc: &'static str,
    pub body: Body,
}

pub(crate) const fn unconverted(version: i64, desc: &'static str) -> Migration {
    Migration {
        version,
        desc,
        body: Body::Unconverted,
    }
}

impl Migration {
    fn run(&self, tx: &Connection) -> Result<()> {
        match self.body {
            Body::Sql(sql) => Ok(tx.execute_batch(sql)?),
            Body::Code(apply) => apply(tx),
            Body::Unconverted => Err(unconverted_refusal()),
        }
    }
}

fn unconverted_refusal() -> Error {
    Error::new("not converted to Rust yet; start the Go daemon on this folder once")
}

static ALL: LazyLock<Vec<Migration>> = LazyLock::new(|| {
    let sql = SQL_MIGRATIONS
        .iter()
        .map(|&(version, desc, sql)| Migration {
            version,
            desc,
            body: Body::Sql(sql),
        });
    let mut all: Vec<Migration> = legacy::LEGACY
        .iter()
        .chain(timestamped::WRITTEN_IN_GO)
        .copied()
        .chain(sql)
        .collect();
    all.sort_by_key(|migration| migration.version);
    all
});

/// Every migration of this build, oldest first.
pub fn all_migrations() -> &'static [Migration] {
    &ALL
}

/// Go's LatestSchemaVersion.
pub fn latest_schema_version() -> i64 {
    ALL.last().map_or(0, |migration| migration.version)
}

#[derive(Default)]
pub struct History {
    pub applied: BTreeSet<i64>,
    pub recorded: i64,
    pub legacy_recorded: i64,
    pub legacy: i64,
}

impl History {
    /// The migrations through `through` that the database lacks.
    pub fn pending(&self, through: i64) -> impl Iterator<Item = &'static Migration> + '_ {
        ALL.iter()
            .take_while(move |migration| migration.version <= through)
            .filter(|migration| {
                if migration.version <= LAST_LEGACY_VERSION {
                    migration.version > self.legacy
                } else {
                    !self.applied.contains(&migration.version)
                }
            })
    }
}

/// Go's readMigrationHistory.
pub fn read_history(conn: &Connection) -> Result<History> {
    let mut history = History::default();
    if sqlite::table_exists(conn, "schema_migrations")? {
        let mut statement = conn.prepare("SELECT version FROM schema_migrations")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let version = scan::int(row, 0)?;
            history.applied.insert(version);
            history.recorded = history.recorded.max(version);
            if version <= LAST_LEGACY_VERSION {
                history.legacy_recorded = history.legacy_recorded.max(version);
            }
        }
    }
    history.legacy = sqlite::legacy_schema_version(conn, history.legacy_recorded)?;
    Ok(history)
}

/// Go's CheckSchema: refuses a database, or the machine.db beside it, that a newer attn migrated. It changes neither.
pub fn check_schema(fs: &Fs, path: &Path) -> Result<()> {
    if in_memory(path) {
        return Ok(());
    }
    let Some(found) = storage_split::schema_path(fs, path)? else {
        return machine_db::check_schema(fs, &machine_db::path_beside(path));
    };
    let history = match read_only_history(fs, &found) {
        Err(HistoryFailure::HotJournal) => recovered_history(fs, &found),
        Err(HistoryFailure::Other(err)) => Err(err),
        Ok(history) => Ok(history),
    }
    .context(|| format!("reading the schema version of {}", found.display()))?;
    let latest = latest_schema_version();
    let unsupported = history
        .applied
        .iter()
        .copied()
        .filter(|&version| {
            version > latest
                || (version > LAST_LEGACY_VERSION && !ALL.iter().any(|m| m.version == version))
        })
        .max();
    if let Some(unsupported) = unsupported {
        return Err(Error::new(format!(
            "the database at {} contains migration {unsupported}, which this attn build does not support (newest database schema version: {}; newest build schema version: {latest}); install an attn build supporting this database's migrations, or restore a backup taken before the upgrade (`attn db restore`)",
            found.display(),
            history.recorded
        )));
    }
    machine_db::check_schema(fs, &machine_db::path_beside(&found))
}

enum HistoryFailure {
    HotJournal,
    Other(Error),
}

/// A read-only connection cannot roll back the journal that a crash left, and SQLite says so.
fn read_only_history(fs: &Fs, path: &Path) -> std::result::Result<History, HistoryFailure> {
    let classify = |err: rusqlite::Error| match err.sqlite_error() {
        Some(failure) if failure.extended_code == rusqlite::ffi::SQLITE_READONLY_ROLLBACK => {
            HistoryFailure::HotJournal
        }
        _ => HistoryFailure::Other(err.into()),
    };
    let conn = db::connect_read_only(fs, path).map_err(classify)?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .map_err(classify)?;
    read_history(&conn).map_err(HistoryFailure::Other)
}

/// Reads a copy of the database and its journal, so the database itself stays as the crash left it.
fn recovered_history(fs: &Fs, path: &Path) -> Result<History> {
    let temp = files::temp_dir();
    let dir = fs
        .create_temp_dir(&temp, "attn-schema-check-")
        .map_err(|err| path_error("mkdir", &temp, &err))?;
    let read = || {
        let recovered = dir.join("attn.db");
        for suffix in ["", "-journal"] {
            let source = storage_split::suffixed(path, suffix);
            let content = fs
                .read(&source)
                .map_err(|err| path_error("open", &source, &err))?;
            let target = storage_split::suffixed(&recovered, suffix);
            fs.write(&target, content, 0o600)
                .map_err(|err| path_error("open", &target, &err))?;
        }
        read_history(&recover(fs, &recovered)?)
    };
    let history = read();
    let _ = fs.remove_dir_all(&dir);
    history
}

#[allow(clippy::disallowed_methods)]
fn recover(_: &Fs, path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?)
}

/// Go's openCurrentDB: a database that needs no migration.
pub fn open_current_db(fs: &Fs, path: &Path) -> Result<Connection> {
    if !in_memory(path) {
        fs.metadata(path)
            .map_err(|err| path_error("stat", path, &err))
            .context(|| format!("opening the database at {}", path.display()))?;
    }
    let conn = sqlite::open_sqlite(fs, path)?;
    let history = read_history(&conn)
        .context(|| format!("reading the schema version of {}", path.display()))?;
    let missing: Vec<&Migration> = history.pending(latest_schema_version()).collect();
    if missing.is_empty() {
        return Ok(conn);
    }
    let named: Vec<String> = missing
        .iter()
        .map(|m| format!("{} {}", m.version, m.desc))
        .collect();
    Err(Error::behind(
        format!(
            "the database at {} is missing {} schema migrations this attn needs ({}); only the daemon upgrades it, so start the daemon (`attn daemon ensure`) and retry",
            path.display(),
            missing.len(),
            named.join(", ")
        ),
        missing.iter().map(|m| m.version).collect(),
    ))
}

/// Go's schemaOfThisBuild: refuses a database that is not at exactly this build's schema.
pub fn schema_of_this_build(fs: &Fs, path: &Path) -> Result<()> {
    let conn = db::connect_read_only(fs, path)?;
    let version = read_history(&conn)?.recorded;
    let latest = latest_schema_version();
    if version != latest {
        return Err(Error::new(format!(
            "the home's database is at schema {version} and this machine's build at {latest}; both machines must run one build"
        )));
    }
    Ok(())
}

/// Go's OpenDBAtSchemaVersion, which makes the databases of an older attn.
pub fn open_db_at_schema_version(fs: &Fs, path: &Path, version: i64) -> Result<Connection> {
    let mut conn = sqlite::open_sqlite(fs, path)?;
    if sqlite::is_empty_database(&conn)?
        && let Some(image) = schema_image::image_at(fs, version)?
    {
        schema_image::copy_schema_image(fs, &mut conn, &image)?;
        return Ok(conn);
    }
    let history = read_history(&conn)?;
    apply_pending(&conn, &history, version)?;
    Ok(conn)
}

/// Refuses before anything is written when a migration that the database lacks cannot run here.
pub(crate) fn refuse_unconverted(history: &History) -> Result<()> {
    match history
        .pending(latest_schema_version())
        .find(|migration| matches!(migration.body, Body::Unconverted))
    {
        Some(migration) => Err(unconverted_refusal().context(format!(
            "migration {} ({})",
            migration.version, migration.desc
        ))),
        None => Ok(()),
    }
}

/// Backs a database up before its first migration, unless it is new.
pub(crate) fn back_up_before_upgrade(
    fs: &Fs,
    conn: &Connection,
    path: &Path,
    history: &History,
    upgrade: &mut SchemaUpgrade,
) -> Result<()> {
    let version = history.recorded.max(history.legacy);
    if version > 0 && !path.as_os_str().is_empty() && !in_memory(path) {
        let taken = backup::before_migration(fs, conn, path, version).context(|| {
            format!(
                "backing up {} before upgrading schema v{version} to v{}",
                path.display(),
                upgrade.to
            )
        })?;
        upgrade.backup_path = taken.to_string_lossy().into_owned();
        crate::log(format_args!(
            "[store] pre-migration backup written to {} (schema v{version} -> v{})",
            upgrade.backup_path, upgrade.to
        ));
    }
    Ok(())
}

/// Go's upgradeSchema.
pub fn upgrade_schema(
    fs: &Fs,
    conn: &Connection,
    path: &Path,
    upgrade: &mut SchemaUpgrade,
) -> Result<()> {
    let history = read_history(conn).context(|| "getting schema version".to_string())?;
    upgrade.from = history.recorded;
    if history.pending(upgrade.to).next().is_none() {
        return Ok(());
    }
    refuse_unconverted(&history)?;
    back_up_before_upgrade(fs, conn, path, &history, upgrade)?;
    apply_pending(conn, &history, upgrade.to)
}

const BASE_SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS sessions (
	id TEXT PRIMARY KEY,
	label TEXT NOT NULL,
	directory TEXT NOT NULL,
	state TEXT NOT NULL DEFAULT 'idle',
	state_since TEXT NOT NULL,
	state_updated_at TEXT NOT NULL,
	todos TEXT,
	last_seen TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS prs (
	id TEXT PRIMARY KEY,
	repo TEXT NOT NULL,
	number INTEGER NOT NULL,
	title TEXT NOT NULL,
	url TEXT NOT NULL,
	role TEXT NOT NULL,
	state TEXT NOT NULL,
	reason TEXT,
	last_updated TEXT NOT NULL,
	last_polled TEXT NOT NULL,
	muted INTEGER NOT NULL DEFAULT 0,
	details_fetched INTEGER NOT NULL DEFAULT 0,
	details_fetched_at TEXT,
	mergeable INTEGER,
	mergeable_state TEXT,
	ci_status TEXT,
	review_status TEXT
);

CREATE TABLE IF NOT EXISTS repos (
	repo TEXT PRIMARY KEY,
	muted INTEGER NOT NULL DEFAULT 0,
	collapsed INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS pr_interactions (
	pr_id TEXT PRIMARY KEY,
	last_visited_at TEXT,
	last_approved_at TEXT,
	last_seen_sha TEXT,
	last_seen_comment_count INTEGER
);

CREATE TABLE IF NOT EXISTS worktrees (
	path TEXT PRIMARY KEY,
	branch TEXT NOT NULL,
	main_repo TEXT NOT NULL,
	created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
	key TEXT PRIMARY KEY,
	value TEXT
);

CREATE TABLE IF NOT EXISTS endpoints (
	id TEXT PRIMARY KEY,
	name TEXT NOT NULL,
	ssh_target TEXT NOT NULL,
	enabled INTEGER NOT NULL DEFAULT 1,
	profile TEXT NOT NULL DEFAULT '',
	created_at TEXT NOT NULL,
	updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS schema_migrations (
	version INTEGER PRIMARY KEY,
	applied_at TEXT NOT NULL
);
";

/// Go's applyPendingMigrations: all of them in one transaction, or none.
pub(crate) fn apply_pending(conn: &Connection, history: &History, through: i64) -> Result<()> {
    db::writing_copies(conn, sqlite::home_setting, |conn| {
        let tx = begin(conn)?;
        tx.execute_batch(BASE_SCHEMA)
            .context(|| "creating the base schema".to_string())?;
        sqlite::record_legacy_schema_versions(&tx, history.legacy_recorded, history.legacy)?;
        for migration in history.pending(through) {
            migration
                .run(&tx)
                .context(|| format!("migration {} ({})", migration.version, migration.desc))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?, datetime('now'))",
                [migration.version],
            )
            .context(|| format!("recording migration {}", migration.version))?;
        }
        Ok(tx.commit()?)
    })
}
