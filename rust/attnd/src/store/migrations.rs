//! Go's internal/store/migrations.go for home.db, from the same files in the same order. The migrations written in Go
//! are not converted: a database that needs one is refused, and the Go daemon brings it up to date.

use std::collections::BTreeSet;
use std::path::Path;

use attn_rt::clock;
use attn_rt::db;
use attn_rt::files::Fs;
use rusqlite::{Connection, TransactionBehavior};

use super::{Result, StoreError};
use crate::unconverted;

include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

const LAST_LEGACY_VERSION: i64 = 171;
const LEGACY_UNVERSIONED_SCHEMA_VERSION: i64 = 10;
/// The SQL migrations that Go's upgradeSchemaWithSplit precedes with Go of its own
/// (internal/store/storage_split.go): moving the disabled plugins to machine.db.
const PRECEDED_BY_GO: &[i64] = &[1797856073771225];

pub struct History {
    applied: BTreeSet<i64>,
    recorded: i64,
    legacy: i64,
}

fn latest() -> i64 {
    SQL_MIGRATIONS
        .iter()
        .map(|(version, ..)| *version)
        .chain(GO_MIGRATIONS.iter().map(|(version, _)| *version))
        .max()
        .unwrap_or_default()
}

fn known(version: i64) -> bool {
    SQL_MIGRATIONS.iter().any(|(known, ..)| *known == version)
        || GO_MIGRATIONS.iter().any(|(known, _)| *known == version)
}

/// Go's readMigrationHistory.
pub fn read_history(conn: &Connection) -> rusqlite::Result<History> {
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
        [],
        |row| row.get(0),
    )?;
    let mut applied = BTreeSet::new();
    if tables != 0 {
        let mut versions = conn.prepare("SELECT version FROM schema_migrations")?;
        for version in versions.query_map([], |row| row.get(0))? {
            applied.insert(version?);
        }
    }
    let recorded = applied.last().copied().unwrap_or_default();
    let legacy_recorded = applied
        .range(..=LAST_LEGACY_VERSION)
        .last()
        .copied()
        .unwrap_or_default();
    let legacy = match legacy_recorded {
        0 => {
            let head_sha: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('prs') WHERE name = 'head_sha'",
                [],
                |row| row.get(0),
            )?;
            if head_sha == 0 {
                0
            } else {
                LEGACY_UNVERSIONED_SCHEMA_VERSION
            }
        }
        recorded => recorded,
    };
    Ok(History {
        applied,
        recorded,
        legacy,
    })
}

/// Go's CheckSchema for home.db.
pub fn refuse_unsupported(path: &Path, history: &History) -> Result<()> {
    let latest = latest();
    let unsupported = history
        .applied
        .iter()
        .copied()
        .filter(|&version| version > latest || (version > LAST_LEGACY_VERSION && !known(version)))
        .max();
    match unsupported {
        Some(version) => Err(StoreError::Refused(format!(
            "the database at {} contains migration {version}, which this attn build does not support (newest database schema version: {}; newest build schema version: {latest}); install an attn build supporting this database's migrations, or restore a backup taken before the upgrade (`attn db restore`)",
            path.display(),
            history.recorded
        ))),
        None => Ok(()),
    }
}

/// Go's machine.db refusal (internal/store/machine_db.go, checkAuxSchemaVersions): its one migration is version 1.
pub fn refuse_unsupported_machine(path: &Path, conn: &Connection) -> Result<()> {
    let history = read_history(conn)?;
    match history
        .applied
        .iter()
        .copied()
        .filter(|&version| version != 1)
        .max()
    {
        Some(version) => Err(StoreError::Refused(format!(
            "unsupported schema version: the machine.db database at {} contains migration {version}, which this attn build does not support (newest database schema version: {}; newest build schema version: 1); install an attn build supporting this database's migrations",
            path.display(),
            history.recorded
        ))),
        None => Ok(()),
    }
}

enum Pending {
    Sql(i64, &'static str, &'static str),
    InGo(i64, String),
}

/// Go's migrationHistory.pending, through the newest migration.
fn pending(history: &History) -> Vec<Pending> {
    let mut pending = Vec::new();
    if history.legacy < LAST_LEGACY_VERSION {
        pending.push(Pending::InGo(
            history.legacy + 1,
            "the legacy migrations up to 171".into(),
        ));
    }
    let mut newer: Vec<Pending> = SQL_MIGRATIONS
        .iter()
        .filter(|(version, ..)| !history.applied.contains(version))
        .map(
            |&(version, slug, sql)| match PRECEDED_BY_GO.contains(&version) {
                true => Pending::InGo(version, slug.replace('_', " ")),
                false => Pending::Sql(version, slug, sql),
            },
        )
        .chain(
            GO_MIGRATIONS
                .iter()
                .filter(|(version, _)| !history.applied.contains(version))
                .map(|&(version, slug)| Pending::InGo(version, slug.replace('_', " "))),
        )
        .collect();
    newer.sort_by_key(|pending| match pending {
        Pending::Sql(version, ..) | Pending::InGo(version, _) => *version,
    });
    pending.extend(newer);
    pending
}

/// Go's upgradeSchema: a backup, then every pending migration in one transaction that may write copies.
/// The SQL migrations a home database still needs, once nothing it needs is a migration only the Go daemon runs.
pub struct Plan {
    history: History,
    pending: Vec<Pending>,
}

pub fn plan(path: &Path, history: History) -> Result<Plan> {
    let pending = pending(&history);
    let in_go: Vec<String> = pending
        .iter()
        .filter_map(|pending| match pending {
            Pending::InGo(version, desc) => Some(format!("{version} {desc}")),
            Pending::Sql(..) => None,
        })
        .collect();
    if !in_go.is_empty() {
        return Err(StoreError::Refused(format!(
            "the database at {} needs migrations that only the Go daemon runs ({}); start the Go daemon on this folder once, then this one",
            path.display(),
            in_go.join(", ")
        )));
    }
    Ok(Plan { history, pending })
}

pub fn upgrade(fs: &Fs, path: &Path, plan: Plan) -> Result<()> {
    let Plan { history, pending } = plan;
    if pending.is_empty() {
        return Ok(());
    }
    let mut conn = db::connect_writing_copies(fs, path, unconverted::home_setting)?;
    if let Some(backup) = premigration_backup(fs, path, history.recorded.max(history.legacy))? {
        conn.execute("VACUUM INTO ?", [backup.display().to_string()])
            .map_err(|err| StoreError::Db(format!("vacuum into {}: {err}", backup.display())))?;
        fs.set_permissions(&backup, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .map_err(|err| {
                let _ = fs.remove_file(&backup);
                StoreError::Db(format!("chmod {}: {err}", backup.display()))
            })?;
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(BASE_SCHEMA)
        .map_err(|err| StoreError::Db(format!("creating the base schema: {err}")))?;
    for pending in pending {
        let Pending::Sql(version, slug, sql) = pending else {
            continue;
        };
        tx.execute_batch(sql).map_err(|err| {
            StoreError::Db(format!(
                "migration {version} ({}): {err}",
                slug.replace('_', " ")
            ))
        })?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?, datetime('now'))",
            [version],
        )
        .map_err(|err| StoreError::Db(format!("recording migration {version}: {err}")))?;
    }
    tx.commit()?;
    conn.close().map_err(|(_, err)| StoreError::from(err))
}

/// Go's backupPreMigration names the file; the database writes it once the writer holds it.
fn premigration_backup(fs: &Fs, path: &Path, version: i64) -> Result<Option<std::path::PathBuf>> {
    if version <= 0 {
        return Ok(None);
    }
    let dir = path.parent().unwrap_or(Path::new(".")).join("backups");
    let mode = |mode| std::os::unix::fs::PermissionsExt::from_mode(mode);
    fs.create_dir_all(&dir, 0o700)
        .map_err(|err| StoreError::Db(format!("create dir {}: {err}", dir.display())))?;
    fs.set_permissions(&dir, mode(0o700))
        .map_err(|err| StoreError::Db(format!("chmod dir {}: {err}", dir.display())))?;
    let at = attn_rt::golang::civil_utc(clock::process().wall());
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        at.year, at.month, at.day, at.hour, at.minute, at.second
    );
    let mut target = dir.join(format!("attn-premigration-{version}-{stamp}.db"));
    for attempt in 2.. {
        match fs.metadata(&target) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => {
                return Err(StoreError::Db(format!(
                    "stat target {}: {err}",
                    target.display()
                )));
            }
            Ok(_) => target = dir.join(format!("attn-premigration-{version}.{attempt}-{stamp}.db")),
        }
    }
    Ok(Some(target))
}
