//! Go's internal/store/machine_db.go: machine.db, which holds what belongs to this machine.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use attn_foundation::setting::{self, Class};
use attn_rt::db;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use rusqlite::{Connection, params_from_iter};

use crate::Log;
use crate::error::{Context, Error, Result, path_error};
use crate::migrations::Body;
use crate::sqlite::{self, MEMORY, begin, in_memory, parent};
use crate::{migrations, scan};

pub const FILE_NAME: &str = "machine.db";

/// Where machine.db belongs for the home.db at `home`.
pub fn path_beside(home: &Path) -> PathBuf {
    sibling(home, FILE_NAME)
}

pub(crate) fn sibling(home: &Path, name: &str) -> PathBuf {
    if home.as_os_str().is_empty() || in_memory(home) {
        return PathBuf::from(MEMORY);
    }
    PathBuf::from(filepath::join(&[&parent(home).to_string_lossy(), name]))
}

pub fn is_machine_setting(key: &str) -> bool {
    setting::class_of(key) == Class::Machine
}

/// A migration of machine.db or mirror.db, which number their own from 1.
#[derive(Clone, Copy)]
pub(crate) struct AuxMigration {
    pub version: i64,
    pub desc: &'static str,
    pub body: Body,
}

const SCHEMA_V1: &str = r"
CREATE TABLE IF NOT EXISTS machine_identity (
	singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
	id TEXT NOT NULL,
	name TEXT NOT NULL DEFAULT '',
	added_at TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS machine_settings (
	key TEXT PRIMARY KEY,
	value TEXT
);

CREATE TABLE IF NOT EXISTS worktrees (
	path TEXT PRIMARY KEY,
	branch TEXT NOT NULL,
	main_repo TEXT NOT NULL,
	created_at TEXT NOT NULL,
	origin TEXT NOT NULL DEFAULT '',
	pinned_at TEXT NOT NULL DEFAULT '',
	observed_at TEXT NOT NULL DEFAULT '',
	head_sha TEXT NOT NULL DEFAULT '',
	detached INTEGER NOT NULL DEFAULT 0,
	dirty INTEGER NOT NULL DEFAULT 0,
	dirty_files INTEGER NOT NULL DEFAULT 0,
	stashes INTEGER NOT NULL DEFAULT 0,
	unpushed INTEGER NOT NULL DEFAULT 0,
	merged_signal TEXT NOT NULL DEFAULT '',
	prunable INTEGER NOT NULL DEFAULT 0,
	last_activity_at TEXT NOT NULL DEFAULT '',
	sweep_status TEXT NOT NULL DEFAULT '',
	sweep_reason TEXT NOT NULL DEFAULT '',
	sweep_at TEXT NOT NULL DEFAULT '',
	refresh_error TEXT NOT NULL DEFAULT '',
	setup_plugins TEXT
);

CREATE TABLE IF NOT EXISTS monitored_worktree_repositories (
	main_repo TEXT PRIMARY KEY NOT NULL
);

CREATE TABLE IF NOT EXISTS forgotten_worktree_pins (
	path TEXT PRIMARY KEY NOT NULL,
	main_repo TEXT NOT NULL,
	pinned_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS repo_integration_branches (
	main_repo TEXT PRIMARY KEY,
	branch TEXT NOT NULL,
	source TEXT NOT NULL,
	resolved_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS repo_merged_branches (
	main_repo TEXT NOT NULL,
	branch TEXT NOT NULL,
	merged_at TEXT NOT NULL DEFAULT '',
	number INTEGER NOT NULL DEFAULT 0,
	url TEXT NOT NULL DEFAULT '',
	head_sha TEXT NOT NULL DEFAULT '',
	observed_at TEXT NOT NULL,
	PRIMARY KEY (main_repo, branch)
);

CREATE TABLE IF NOT EXISTS worktree_sweep_log (
	id TEXT PRIMARY KEY,
	path TEXT NOT NULL,
	main_repo TEXT NOT NULL,
	branch TEXT NOT NULL DEFAULT '',
	action TEXT NOT NULL,
	reason TEXT NOT NULL DEFAULT '',
	at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_worktree_sweep_log_at ON worktree_sweep_log(at DESC, id DESC);

CREATE TABLE IF NOT EXISTS saved_checkouts (
	generation TEXT PRIMARY KEY,
	main_repo TEXT NOT NULL,
	path TEXT NOT NULL,
	branch TEXT NOT NULL,
	phase TEXT NOT NULL,
	ref TEXT NOT NULL,
	git_commit TEXT NOT NULL DEFAULT '',
	head TEXT NOT NULL DEFAULT '',
	git_dir TEXT NOT NULL DEFAULT '',
	ignored TEXT NOT NULL DEFAULT '[]',
	failure TEXT NOT NULL DEFAULT '',
	created_at TEXT NOT NULL,
	updated_at TEXT NOT NULL,
	setup_plugins TEXT,
	setup TEXT NOT NULL DEFAULT '[]',
	owner_profile TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS saved_checkouts_branch ON saved_checkouts(main_repo, branch);
CREATE INDEX IF NOT EXISTS saved_checkouts_path ON saved_checkouts(path);

CREATE TABLE IF NOT EXISTS adapter_terminals (
	terminal_id TEXT PRIMARY KEY,
	owner TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS supervised_parks (
	child TEXT PRIMARY KEY,
	parked_at TEXT NOT NULL,
	restart_attempt INTEGER NOT NULL DEFAULT 0,
	exit_at TEXT NOT NULL DEFAULT '',
	exit_code INTEGER,
	exit_signal TEXT NOT NULL DEFAULT '',
	exit_error TEXT NOT NULL DEFAULT ''
);
";

const WAITING_FACTS: &str = "CREATE TABLE waiting_facts (
	seq INTEGER PRIMARY KEY AUTOINCREMENT,
	id TEXT NOT NULL UNIQUE,
	name TEXT NOT NULL,
	subject TEXT NOT NULL,
	payload TEXT NOT NULL,
	source TEXT NOT NULL,
	created_at TEXT NOT NULL
)";

const WAITING_JOBS: &str = "CREATE TABLE waiting_jobs (
	seq INTEGER PRIMARY KEY AUTOINCREMENT,
	id TEXT NOT NULL UNIQUE,
	kind TEXT NOT NULL,
	payload TEXT NOT NULL
)";

const MIGRATIONS: &[AuxMigration] = &[
    AuxMigration {
        version: 1,
        desc: "initial machine schema",
        body: Body::Sql(SCHEMA_V1),
    },
    AuxMigration {
        version: 2,
        desc: "facts that wait for the event log",
        body: Body::Sql(WAITING_FACTS),
    },
    AuxMigration {
        version: 3,
        desc: "jobs that wait for the queue",
        body: Body::Sql(WAITING_JOBS),
    },
];

/// Go's connectAuxSQLite.
pub(crate) fn connect_aux(fs: &Fs, path: &Path) -> Result<Connection> {
    if !in_memory(path) {
        let dir = parent(path);
        sqlite::make_dir(fs, &dir)?;
    }
    sqlite::connect(fs, path)
}

fn check_versions(
    conn: &Connection,
    path: &Path,
    label: &str,
    migrations: &[AuxMigration],
) -> Result<BTreeSet<i64>> {
    let failed = || format!("reading {label} schema version of {}", path.display());
    let mut applied = BTreeSet::new();
    if !sqlite::table_exists(conn, "schema_migrations").context(failed)? {
        return Ok(applied);
    }
    let mut statement = conn
        .prepare("SELECT version FROM schema_migrations")
        .context(failed)?;
    let mut rows = statement.query([]).context(failed)?;
    while let Some(row) = rows.next().context(failed)? {
        applied.insert(scan::int(row, 0).context(failed)?);
    }
    let latest = migrations.iter().map(|m| m.version).max().unwrap_or(0);
    let recorded = applied.iter().copied().max().unwrap_or(0).max(0);
    let unsupported = applied
        .iter()
        .copied()
        .filter(|&v| v > latest || !migrations.iter().any(|m| m.version == v))
        .max()
        .filter(|&v| v > 0);
    if let Some(unsupported) = unsupported {
        return Err(Error::new(format!(
            "unsupported schema version: the {label} database at {} contains migration {unsupported}, which this attn build does not support (newest database schema version: {recorded}; newest build schema version: {latest}); install an attn build supporting this database's migrations",
            path.display()
        )));
    }
    Ok(applied)
}

pub(crate) fn run_migrations(
    conn: &Connection,
    path: &Path,
    label: &str,
    migrations: &[AuxMigration],
    log: Log<'_>,
) -> Result<()> {
    let applied = check_versions(conn, path, label, migrations)?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)")
        .context(|| format!("init {label} schema_migrations"))?;
    for migration in migrations {
        if applied.contains(&migration.version) {
            continue;
        }
        let tx = begin(conn)?;
        let applied = match migration.body {
            Body::Sql(sql) => tx.execute_batch(sql).map_err(Error::from),
            Body::Code(apply) => apply(&tx),
            Body::Logged(apply) => apply(&tx, log),
        };
        applied.context(|| {
            format!(
                "{label} migration {} ({})",
                migration.version, migration.desc
            )
        })?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?, datetime('now'))",
            [migration.version],
        )
        .context(|| format!("record {label} migration {}", migration.version))?;
        tx.commit()?;
    }
    Ok(())
}

/// Go's checkMachineSchema: refuses a machine.db that a newer attn migrated, and changes nothing.
pub(crate) fn check_schema(fs: &Fs, path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || in_memory(path) {
        return Ok(());
    }
    match fs.metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(path_error("stat", path, &err)
                .context(format!("checking machine.db at {}", path.display())));
        }
        Ok(_) => {}
    }
    let conn = db::connect_read_only(fs, path)
        .map_err(Error::from)
        .context(|| format!("reading machine.db schema version of {}", path.display()))?;
    check_versions(&conn, path, FILE_NAME, MIGRATIONS).map(drop)
}

/// Go's openMachineDB.
pub fn open(fs: &Fs, path: &Path, log: Log<'_>) -> Result<Connection> {
    let conn = connect_aux(fs, path)
        .context(|| format!("reading machine.db schema version of {}", path.display()))?;
    run_migrations(&conn, path, FILE_NAME, MIGRATIONS, log)?;
    Ok(conn)
}

/// Go's exportDisabledPluginsToMachine.
pub(crate) fn export_disabled_plugins(home: &Connection, machine: &Connection) -> Result<()> {
    if !sqlite::table_exists(home, "settings")? {
        return Ok(());
    }
    let mut query = String::from("SELECT value FROM settings WHERE key = ?");
    if sqlite::column_exists(home, "settings", "copied_from")? {
        query.push_str(" AND copied_from = ''");
    }
    let key: &str = &setting::DISABLED_PLUGINS.key;
    let value = {
        let read = || format!("read {key} from home.db");
        let mut statement = home.prepare(&query).context(read)?;
        let mut rows = statement.query([key]).context(read)?;
        match rows.next().context(read)? {
            None => return Ok(()),
            Some(row) => scan::optional_text(row, 0).context(read)?,
        }
    };
    machine
        .execute(
            "INSERT OR IGNORE INTO machine_settings (key, value) VALUES (?, ?)",
            (key, value),
        )
        .context(|| format!("copy {key} into machine.db"))?;
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub id: scan::Text,
    pub name: scan::Text,
    pub added_at: scan::Text,
}

fn identity_of(conn: &Connection, query: &str) -> Result<Option<Identity>> {
    let mut statement = conn.prepare(query)?;
    let mut rows = statement.query([])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let identity = Identity {
        id: scan::text(row, 0)?,
        name: scan::text(row, 1)?,
        added_at: scan::text(row, 2)?,
    };
    Ok((!identity.id.is_empty()).then_some(identity))
}

/// Go's readMachineIdentity: none until machine.db has one with an id.
pub fn read_identity(machine: &Connection) -> Result<Option<Identity>> {
    identity_of(
        machine,
        "SELECT id, name, added_at FROM machine_identity WHERE singleton = 1",
    )
}

pub(crate) fn seed_identity(machine: &Connection, identity: &Identity) -> Result<()> {
    if identity.id.is_empty() {
        return Ok(());
    }
    machine.execute(
        "INSERT OR IGNORE INTO machine_identity (singleton, id, name, added_at) VALUES (1, ?, ?, ?)",
        (&identity.id, &identity.name, &identity.added_at),
    )?;
    Ok(())
}

pub(crate) fn home_self_identity(home: &Connection) -> Result<Option<Identity>> {
    if !sqlite::table_exists(home, "machines").unwrap_or(false) {
        return Ok(None);
    }
    identity_of(
        home,
        "SELECT id, name, added_at FROM machines WHERE transport = 'self'",
    )
}

/// Go's readMachineSettings.
pub fn read_settings(machine: &Connection) -> Result<BTreeMap<String, String>> {
    let read = || "read machine settings".to_string();
    let mut statement = machine
        .prepare("SELECT key, value FROM machine_settings")
        .context(read)?;
    let mut rows = statement.query([]).context(read)?;
    let mut settings = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let key = scan::text(row, 0).context(read)?.into_string();
        let value = scan::optional_text(row, 1)
            .context(read)?
            .unwrap_or_default();
        settings.insert(key, value.into_string());
    }
    Ok(settings)
}

/// Go's exportMachineDataFromLegacy: once, while machine.db has no identity.
pub(crate) fn export_from_legacy(home: &Connection, machine: &Connection) -> Result<()> {
    if read_identity(machine)?.is_some() {
        return Ok(());
    }
    let own = home_self_identity(home)?;
    let tx = begin(machine)?;
    if let Some(identity) = own {
        seed_identity(&tx, &identity).context(|| "export machine identity".to_string())?;
    }
    for table in migrations::LEGACY_MACHINE_TABLES {
        copy_table_rows(home, &tx, table, table, "")
            .context(|| format!("export machine table {table}"))?;
    }
    let mut query = String::from("SELECT key, value FROM settings");
    if sqlite::column_exists(home, "settings", "copied_from")? {
        query.push_str(" WHERE copied_from = ''");
    }
    {
        let mut statement = home
            .prepare(&query)
            .context(|| "read legacy settings".to_string())?;
        let mut rows = statement
            .query([])
            .context(|| "read legacy settings".to_string())?;
        while let Some(row) = rows.next()? {
            let key = scan::text(row, 0)?;
            let value = scan::optional_text(row, 1)?;
            if !is_machine_setting(&key.lossy()) {
                continue;
            }
            tx.execute(
                "INSERT OR REPLACE INTO machine_settings (key, value) VALUES (?, ?)",
                (&key, &value),
            )
            .context(|| {
                format!(
                    "export machine setting {}",
                    attn_rt::golang::quote(&key.lossy())
                )
            })?;
        }
    }
    Ok(tx.commit()?)
}

/// Go's readSelfMachineID: the id that a home.db gives its own machine, empty before there is a table of machines.
pub fn read_self_machine_id(home: &Connection) -> Result<String> {
    let id = home.query_row(
        "SELECT id FROM machines WHERE transport = 'self'",
        [],
        |row| Ok(scan::text(row, 0)),
    );
    match id {
        Ok(id) => Ok(id?.into_string()),
        Err(err) => {
            if !matches!(sqlite::table_exists(home, "machines"), Ok(true)) {
                return Ok(String::new());
            }
            Err(Error::from(err).context("this database names no machine of its own"))
        }
    }
}

/// Copies the columns that both tables have, with their values as they are stored. Nothing without the source table.
pub fn copy_table_rows(
    source: &Connection,
    destination: &Connection,
    from: &str,
    to: &str,
    filter: &str,
) -> Result<()> {
    if !sqlite::table_exists(source, from)? {
        return Ok(());
    }
    let taken: BTreeSet<String> = sqlite::table_columns(destination, to)?
        .into_iter()
        .collect();
    let common: Vec<String> = sqlite::table_columns(source, from)?
        .into_iter()
        .filter(|column| taken.contains(column))
        .collect();
    if common.is_empty() {
        return Ok(());
    }
    let columns = common.join(", ");
    let mut select = format!("SELECT {columns} FROM {from}");
    if !filter.is_empty() {
        select.push_str(" WHERE ");
        select.push_str(filter);
    }
    let mut selected = source.prepare(&select)?;
    let mut rows = selected.query([])?;
    let places = vec!["?"; common.len()].join(", ");
    let mut insert = destination.prepare(&format!(
        "INSERT OR REPLACE INTO {to} ({columns}) VALUES ({places})"
    ))?;
    while let Some(row) = rows.next()? {
        let values = (0..common.len())
            .map(|at| row.get_ref(at))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        insert.execute(params_from_iter(values))?;
    }
    Ok(())
}
