//! Go's internal/daemon/migration_failure.go: what a failed database upgrade leaves for the app to read.

use std::path::{Path, PathBuf};

use attn_foundation::{buildinfo, config};
use attn_rt::bus::Logf;
use attn_rt::files::Fs;
use attn_rt::{clock, golang};
use attn_schema::storage_split::HOME_FILE_NAME;
use attn_schema::{Error, OpenFailure, SchemaUpgrade, machine_db, mirror_db, open_upgraded_store};
use attn_store::{Opened, Options, Store};
use serde::Serialize;

const MIGRATION_FAILURE_FILE_NAME: &str = "migration-failure.json";

#[derive(Serialize)]
struct MigrationFailure {
    daemon_log_path: String,
    data_dir: String,
    database_path: String,
    backup_path: String,
    schema_version_from: i64,
    schema_version_to: i64,
    error: String,
    binary_version: String,
    binary_commit: String,
    failed_at: String,
}

/// The store over a folder's databases as this build's migrations leave them, the name of the machine that machine.db is
/// of, and what was done to home.db. A refusal carries the upgrade that was under way.
fn open_upgraded(
    fs: &Fs,
    database: &Path,
    logf: Logf,
) -> Result<(Store, String, SchemaUpgrade), OpenFailure> {
    let opened = open_upgraded_store(fs, database)?;
    let upgrade = opened.upgrade;
    let over = || {
        let own = machine_db::read_identity(&opened.machine)?
            .ok_or_else(|| Error::new("machine.db names no machine"))?;
        let databases = Opened {
            path: database.into(),
            home: opened.home,
            machine: opened.machine,
            mirror: opened.mirror,
        };
        let options = Options {
            clock: clock::process(),
            logf,
            open_mirror: Box::new(|fs, path| {
                mirror_db::open(fs, path).map_err(|err| err.to_string())
            }),
        };
        let store =
            Store::over(fs, databases, options).map_err(|err| Error::new(err.to_string()))?;
        Ok((store, own.name.into_string()))
    };
    match over() {
        Ok((store, home_name)) => Ok((store, home_name, upgrade)),
        Err(error) => Err(OpenFailure { upgrade, error }),
    }
}

/// Go's openStore, with the name of the machine that machine.db is of.
pub(super) fn open_store(fs: &Fs, data_root: &Path, logf: Logf) -> Result<(Store, String), String> {
    let database = data_root.join(HOME_FILE_NAME);
    let marker = data_root.join(MIGRATION_FAILURE_FILE_NAME);
    let (store, home_name, upgrade) = match open_upgraded(fs, &database, logf.clone()) {
        Ok(opened) => opened,
        Err(OpenFailure { upgrade, error }) => {
            let failure = MigrationFailure {
                daemon_log_path: config::log_path(),
                data_dir: data_root.display().to_string(),
                database_path: database.display().to_string(),
                backup_path: upgrade.backup_path,
                schema_version_from: upgrade.from,
                schema_version_to: upgrade.to,
                error: error.to_string(),
                binary_version: buildinfo::get().version.clone(),
                binary_commit: buildinfo::get().git_commit.clone(),
                failed_at: golang::rfc3339(clock::process().wall()),
            };
            logf(format!("database upgrade failed: {error}"));
            let opening = format!("opening the database at {}: {error}", database.display());
            return Err(match write_marker(fs, &marker, &failure) {
                Ok(()) => format!("{opening} (details in {})", marker.display()),
                Err(err) => {
                    logf(format!(
                        "could not write the migration failure marker {}: {err}",
                        marker.display()
                    ));
                    format!("{opening} (the failure marker could not be written: {err})")
                }
            });
        }
    };
    if !upgrade.backup_path.is_empty() || upgrade.from < upgrade.to {
        logf(format!(
            "database {} applied schema migrations (previous v{}, build requires v{}); backup {}",
            database.display(),
            upgrade.from,
            upgrade.to,
            upgrade.backup_path
        ));
    }
    if let Err(err) = fs.remove_file(&marker)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        logf(format!(
            "could not remove the stale migration failure marker {}: {err}",
            marker.display()
        ));
    }
    Ok((store, home_name))
}

fn write_marker(fs: &Fs, path: &Path, failure: &MigrationFailure) -> Result<(), String> {
    let mut data = golang::json_indent(failure).map_err(|err| err.to_string())?;
    data.push('\n');
    if let Some(dir) = path.parent() {
        fs.create_dir_all(dir, 0o700)
            .map_err(|err| err.to_string())?;
    }
    let staged = PathBuf::from(format!("{}.tmp.{}", path.display(), std::process::id()));
    fs.write(&staged, data, 0o600)
        .map_err(|err| err.to_string())?;
    fs.rename(&staged, path).map_err(|err| {
        let _ = fs.remove_file(&staged);
        err.to_string()
    })
}
