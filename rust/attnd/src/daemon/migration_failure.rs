//! Go's internal/daemon/migration_failure.go: what a failed database upgrade leaves for the app to read.

use std::path::{Path, PathBuf};

use attn_foundation::logging::Logger;
use attn_foundation::{buildinfo, config};
use attn_rt::files::Fs;
use attn_rt::{clock, golang};
use attn_schema::OpenFailure;
use attn_schema::storage_split::HOME_FILE_NAME;
use serde::Serialize;

use crate::store::Store;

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

/// Go's openStore.
pub(super) fn open_store(fs: &Fs, data_root: &Path, log: &Logger) -> Result<Store, String> {
    let database = data_root.join(HOME_FILE_NAME);
    let marker = data_root.join(MIGRATION_FAILURE_FILE_NAME);
    let (store, upgrade) = match Store::open(fs, data_root) {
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
            log.info(&format!("database upgrade failed: {error}"));
            let opening = format!("opening the database at {}: {error}", database.display());
            return Err(match write_marker(fs, &marker, &failure) {
                Ok(()) => format!("{opening} (details in {})", marker.display()),
                Err(err) => {
                    log.info(&format!(
                        "could not write the migration failure marker {}: {err}",
                        marker.display()
                    ));
                    format!("{opening} (the failure marker could not be written: {err})")
                }
            });
        }
    };
    if !upgrade.backup_path.is_empty() || upgrade.from < upgrade.to {
        log.info(&format!(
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
        log.info(&format!(
            "could not remove the stale migration failure marker {}: {err}",
            marker.display()
        ));
    }
    Ok(store)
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
