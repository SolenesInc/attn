//! Go's internal/store/migrations.go: which migrations a database has, which it lacks, and how it gets them.

mod legacy;
mod migration_1791667794877795_remove_crew_restart;
mod migration_1791676859283008_remove_outposts;
mod migration_1792096233604386_crew_member_file_names;
mod migration_1792371295625260_split_session_labels;
mod migration_1792435339090792_per_source_session_cost;
mod migration_1793388869817139_answer_entry_kind;
mod migration_1793408289794144_crew_members;
mod migration_1793418267734801_garden_parties;
mod migration_1793534250941634_fold_role_stopping_points;
mod migration_1793536610325282_fold_pending_delegation_stopping_points;
mod migration_1793553319459747_drop_codex_cost_observations;
mod migration_1793572036186130_name_paused_seeds_parked;
mod migration_1793603673200737_index_parked_seeds;
mod migration_1793828999085389_move_seed_reminders_out_of_seed_documents;
mod migration_1794152733866139_move_seed_bodies_out_of_seed_documents;
mod migration_1795338125260106_name_the_harness_stored_crew_and_the_advisor_run;
mod migration_1795345861187375_backfill_codex_adapter_terminals;
mod migration_1795348015053781_name_the_harness_new_sessions_ran_on;
mod migration_1795434433082663_name_models_by_their_catalog_id;
mod migration_1795466678307445_backfill_dispatch_machine;
mod migration_1795485089532374_backfill_seed_automation_id;
mod migration_1795743017234424_machine_ids_in_stored_data;
mod migration_1795791471971587_self_machine_takes_the_hostname;
mod migration_1795810551524491_notebook_folders_keep_their_copy_name;
mod migration_1795819946755585_home_desktop;
mod migration_1795955813372625_seed_waits;
mod migration_1796389275955653_backfill_join_queue;
mod migration_1796682782768354_seed_file_rename;
mod migration_1796690550440126_file_activity_profile_id;
mod migration_1797820455296654_align_outpost_self_machine_id_from_copied_sessions;
mod migration_1797823533331608_recent_locations_profile_id;
mod migration_1797838018224678_split_home_machine_mirror_storage;
mod migration_1797979572636696_view_tiles_leave_desktops;
mod migration_1797985168201440_drop_stored_views;
mod migration_1798072600544583_drafts_hold_ask_answers_and_annotations;
mod migration_1798473130733771_exact_model_names;
mod migration_1798680000262946_session_runtime_standing_verdict_and_proposal;
mod migration_1798760292110343_retire_modules_enabled_setting;
mod timestamped;

pub(crate) use legacy::new_profile_entity_id;
pub(crate) use migration_1798680000262946_session_runtime_standing_verdict_and_proposal::backfill_standing_verdicts;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use attn_rt::db;
use attn_rt::files::{self, Fs};
use rusqlite::{Connection, OpenFlags};

use crate::error::{Context, Error, Result, path_error};
use crate::sqlite::{self, SchemaUpgrade, begin, in_memory};
use crate::{Log, backup, machine_db, scan, schema_image, storage_split};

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
    Logged(fn(&Connection, Log<'_>) -> Result<()>),
}

#[derive(Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub desc: &'static str,
    pub body: Body,
}

impl Migration {
    fn run(&self, tx: &Connection, log: Log<'_>) -> Result<()> {
        match self.body {
            Body::Sql(sql) => Ok(tx.execute_batch(sql)?),
            Body::Code(apply) => apply(tx),
            Body::Logged(apply) => apply(tx, log),
        }
    }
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
        .chain(timestamped::WRITTEN_IN_CODE)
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
        Some(failure) if failure.extended_code.get() == rusqlite::ffi::SQLITE_READONLY_ROLLBACK => {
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
            let target = storage_split::suffixed(&recovered, suffix);
            storage_split::copy_file_private(fs, &source, &target)?;
        }
        read_history(&recover(fs, &recovered)?)
    };
    let history = read();
    let _ = fs.remove_dir_all(&dir);
    history
}

fn recover(_: &Fs, path: &Path) -> Result<Connection> {
    #[expect(
        clippy::disallowed_methods,
        reason = "schema migration runs on the database worker thread"
    )]
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    Ok(conn)
}

/// A database that needs no migration.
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

/// Refuses a database that is not at exactly this build's schema.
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

/// Makes the databases of an older attn.
pub fn open_db_at_schema_version(
    fs: &Fs,
    path: &Path,
    version: i64,
    log: Log<'_>,
) -> Result<Connection> {
    let mut conn = sqlite::open_sqlite(fs, path)?;
    if sqlite::is_empty_database(&conn)?
        && let Some(image) = schema_image::image_at(fs, version, log)?
    {
        schema_image::copy_schema_image(fs, &mut conn, &image)?;
        return Ok(conn);
    }
    let history = read_history(&conn)?;
    apply_pending(&conn, &history, version, log)?;
    Ok(conn)
}

/// Backs a database up before its first migration, unless it is new.
pub(crate) fn back_up_before_upgrade(
    fs: &Fs,
    conn: &Connection,
    path: &Path,
    history: &History,
    upgrade: &mut SchemaUpgrade,
    log: Log<'_>,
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
        log(format!(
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
    log: Log<'_>,
) -> Result<()> {
    let history = read_history(conn).context(|| "getting schema version".to_string())?;
    upgrade.from = history.recorded;
    if history.pending(upgrade.to).next().is_none() {
        return Ok(());
    }
    back_up_before_upgrade(fs, conn, path, &history, upgrade, log)?;
    apply_pending(conn, &history, upgrade.to, log)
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
pub(crate) fn apply_pending(
    conn: &Connection,
    history: &History,
    through: i64,
    log: Log<'_>,
) -> Result<()> {
    db::writing_copies(conn, sqlite::home_setting, |conn| {
        let tx = begin(conn)?;
        tx.execute_batch(BASE_SCHEMA)
            .context(|| "creating the base schema".to_string())?;
        sqlite::record_legacy_schema_versions(&tx, history.legacy_recorded, history.legacy)?;
        for migration in history.pending(through) {
            migration
                .run(&tx, log)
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

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_methods,
        reason = "test code exercises runtime and filesystem primitives directly"
    )]

    use attn_rt::golang::valid_stamp;

    use super::*;

    #[test]
    fn every_migration_has_a_timestamp_of_its_own() {
        for pair in all_migrations().windows(2) {
            assert!(pair[0].version < pair[1].version, "{}", pair[1].version);
        }
        let after_legacy = SQL_MIGRATIONS
            .iter()
            .map(|&(version, ..)| version)
            .chain(timestamped::WRITTEN_IN_CODE.iter().map(|m| m.version));
        for version in after_legacy {
            assert!(version > LAST_LEGACY_VERSION, "{version}");
            assert!(version < 1 << 53, "{version}");
            let id = version.to_string();
            match id.len() {
                14 => assert!(valid_stamp(&format!("{}-{}", &id[..8], &id[8..])), "{id}"),
                length => assert_eq!(length, 16, "{id}"),
            }
        }
        for &(version, _, sql) in SQL_MIGRATIONS {
            assert!(!sql.is_empty(), "{version}");
        }
    }

    #[test]
    fn a_stored_moving_model_name_becomes_the_version_it_ran() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("home.db");
        let conn = attn_rt::files::here(|fs| {
            open_db_at_schema_version(fs, &path, 1798473130733771 - 1, &|_| {}).unwrap()
        });
        conn.execute_batch(
            r#"INSERT INTO delegation_preference_revisions (revision, config, created_at)
                VALUES (7, '{"roles":[{"choices":[{"selection":{"harness":"claude","model":"opus"}},{"selection":{"harness":"agy","model":"opus"}}],"instructions":"say \"model\":\"opus\""}]}', '');
            INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at) VALUES
                (1, 'Sheriff', 1, 1, '{"launch":{"driver":"claude","model":"sonnet","effort":"high","advisor":"opus"}}', '', ''),
                (2, 'Watch', 1, 1, '{"launch":{"driver":"agy","model":"opus"}}', '', '');
            INSERT INTO settings (key, value) VALUES
                ('default_terminal_model_claude', 'fable[1m]'),
                ('default_terminal_model_agy', 'opus'),
                ('model_calls.model', 'light'),
                ('activity.config', '{"agent":"claude","model":"haiku"}'),
                ('new_chat_model', 'default'),
                ('theme', 'opus');"#,
        )
        .unwrap();
        super::migration_1798473130733771_exact_model_names::apply(&conn).unwrap();
        super::migration_1798473130733771_exact_model_names::apply(&conn).unwrap();
        let one = |query: &str| {
            conn.query_row(query, [], |row| row.get::<_, String>(0))
                .unwrap()
        };
        assert_eq!(
            one("SELECT config FROM delegation_preference_revisions WHERE revision = 7"),
            r#"{"roles":[{"choices":[{"selection":{"harness":"claude","model":"claude-opus-5-6"}},{"selection":{"harness":"agy","model":"opus"}}],"instructions":"say \"model\":\"opus\""}]}"#
        );
        let automation = |id: i64| {
            one(&format!(
                "SELECT spec_json FROM automation_definitions WHERE id = {id}"
            ))
        };
        assert_eq!(
            automation(1),
            r#"{"launch":{"driver":"claude","model":"claude-sonnet-5-6","effort":"high","advisor":"claude-opus-5-6"}}"#
        );
        assert_eq!(
            automation(2),
            r#"{"launch":{"driver":"agy","model":"opus"}}"#
        );
        let setting = |key: &str| one(&format!("SELECT value FROM settings WHERE key = '{key}'"));
        assert_eq!(
            setting("default_terminal_model_claude"),
            "claude-fable-5-2[1m]"
        );
        assert_eq!(setting("default_terminal_model_agy"), "opus");
        assert_eq!(setting("model_calls.model"), "light");
        assert_eq!(
            setting("activity.config"),
            r#"{"agent":"claude","model":"claude-haiku-5-5"}"#
        );
        assert_eq!(setting("new_chat_model"), "");
        assert_eq!(setting("theme"), "opus");
    }
}
