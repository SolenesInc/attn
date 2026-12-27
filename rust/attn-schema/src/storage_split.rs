//! Go's internal/store/storage_split.go: how a folder's databases are opened, and how the single database of an older
//! attn becomes home.db, machine.db and mirror.db.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use rusqlite::Connection;

use crate::error::{Context, Error, Result, path_error, rename_error};
use crate::migrations::{self, apply_pending, latest_schema_version, read_history};
use crate::sqlite::{self, SchemaUpgrade, in_memory, parent};
use crate::{Log, machine_db, mirror_db, schema_image};

pub const HOME_FILE_NAME: &str = "home.db";
const LEGACY_FILE_NAME: &str = "attn.db";
pub(crate) const SPLIT_STORAGE_VERSION: i64 = 1_797_838_018_224_678;
const MOVE_DISABLED_PLUGINS_VERSION: i64 = 1_797_856_073_771_225;

/// The databases of a folder, open and up to date. mirror.db is there only where a home sends copies.
pub struct OpenStore {
    pub home: Connection,
    pub machine: Connection,
    pub mirror: Option<Connection>,
    /// What `open_upgraded_store` did to home.db; nothing from `open_current_store`.
    pub upgrade: SchemaUpgrade,
}

/// Why a folder was not opened, with what had happened to its home.db by then.
#[derive(Debug)]
pub struct OpenFailure {
    pub upgrade: SchemaUpgrade,
    pub error: Error,
}

/// The file name with `suffix` after it, such as SQLite's "-wal".
pub(crate) fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    PathBuf::from(name)
}

fn file_exists(fs: &Fs, path: &Path) -> bool {
    fs.metadata(path).is_ok()
}

pub(crate) fn remove_database(fs: &Fs, path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = fs.remove_file(suffixed(path, suffix));
    }
}

pub(crate) fn copy_file_private(fs: &Fs, from: &Path, to: &Path) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut source = fs
        .open(std::fs::OpenOptions::new().read(true), from)
        .map_err(|err| path_error("open", from, &err))?;
    let mut how = std::fs::OpenOptions::new();
    how.create(true).write(true).truncate(true).mode(0o600);
    let mut target = fs
        .open(&how, to)
        .map_err(|err| path_error("open", to, &err))?;
    let written = std::io::copy(&mut source, &mut target)
        .map_err(|err| path_error("write", to, &err))
        .and_then(|_| files::close(target).map_err(|err| path_error("close", to, &err)));
    if let Err(err) = written {
        let _ = fs.remove_file(to);
        return Err(err);
    }
    fs.set_permissions(to, std::fs::Permissions::from_mode(0o600))
        .map_err(|err| path_error("chmod", to, &err))
}

fn legacy_path(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty()
        || in_memory(path)
        || path.file_name().is_none_or(|name| name != HOME_FILE_NAME)
    {
        return None;
    }
    Some(PathBuf::from(filepath::join(&[
        &parent(path).to_string_lossy(),
        LEGACY_FILE_NAME,
    ])))
}

/// Go's checkSchemaPath: the database that says which schema a folder has, if there is one.
pub(crate) fn schema_path(fs: &Fs, path: &Path) -> Result<Option<PathBuf>> {
    match fs.metadata(path) {
        Ok(_) => Ok(Some(path.to_path_buf())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(legacy_path(path).filter(|legacy| file_exists(fs, legacy)))
        }
        Err(err) => Err(path_error("stat", path, &err)
            .context(format!("checking the database at {}", path.display()))),
    }
}

/// Go's migrateLegacySingleDB: what it did, or none for a folder without an attn.db to split. It works on copies, so
/// attn.db stays until home.db is in place.
fn migrate_legacy_single_database(
    fs: &Fs,
    path: &Path,
    log: Log<'_>,
) -> std::result::Result<Option<SchemaUpgrade>, OpenFailure> {
    let Some(legacy) = legacy_path(path) else {
        return Ok(None);
    };
    if file_exists(fs, path) || !file_exists(fs, &legacy) {
        return Ok(None);
    }
    let mut upgrade = SchemaUpgrade::of(path);
    let staging = [
        suffixed(path, ".migrating"),
        suffixed(&machine_db::path_beside(path), ".migrating"),
        suffixed(&mirror_db::path_beside(path), ".migrating"),
    ];
    let split = migrations::check_schema(fs, &legacy).and_then(|()| {
        staging.iter().for_each(|file| remove_database(fs, file));
        let split = split_copies(fs, path, &legacy, &staging, &mut upgrade, log);
        staging.iter().for_each(|file| remove_database(fs, file));
        split
    });
    match split {
        Ok(()) => Ok(Some(upgrade)),
        Err(error) => Err(OpenFailure { upgrade, error }),
    }
}

fn split_copies(
    fs: &Fs,
    path: &Path,
    legacy: &Path,
    staging: &[PathBuf; 3],
    upgrade: &mut SchemaUpgrade,
    log: Log<'_>,
) -> Result<()> {
    let [staging_home, staging_machine, staging_mirror] = staging;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let source = suffixed(legacy, suffix);
        if !suffix.is_empty() && !file_exists(fs, &source) {
            continue;
        }
        copy_file_private(fs, &source, &suffixed(staging_home, suffix))
            .context(|| format!("stage legacy {}", source.display()))?;
    }
    let home = sqlite::open_sqlite(fs, staging_home)?;
    let machine_path = machine_db::path_beside(path);
    let use_existing_machine = file_exists(fs, &machine_path);
    let machine_target = if use_existing_machine {
        &machine_path
    } else {
        staging_machine
    };
    let machine = machine_db::open(fs, machine_target, log)?;
    let mut mirror = None;
    let upgraded = upgrade_with_split(
        fs,
        &home,
        &machine,
        &mut mirror,
        staging_mirror,
        upgrade,
        log,
    );
    let closed_home = sqlite::close(fs, home, staging_home);
    let closed_machine = sqlite::close(fs, machine, machine_target);
    let created_mirror = mirror.is_some();
    let closed_mirror = mirror.map_or(Ok(()), |mirror| sqlite::close(fs, mirror, staging_mirror));
    upgraded?;
    closed_home.and(closed_machine).and(closed_mirror)?;

    let install = |from: &Path, to: &Path, what: &str| {
        fs.rename(from, to)
            .map_err(|err| rename_error(from, to, &err))
            .context(|| format!("install migrated {what}"))
    };
    if !use_existing_machine {
        install(staging_machine, &machine_path, "machine.db")?;
    }
    let mirror_path = mirror_db::path_beside(path);
    if created_mirror && !file_exists(fs, &mirror_path) {
        install(staging_mirror, &mirror_path, "mirror.db")?;
    }
    install(staging_home, path, "home.db")?;
    remove_database(fs, legacy);
    log(format!(
        "[store] migrated legacy {} into {} + {} (backup: {})",
        legacy.display(),
        path.display(),
        machine_path.display(),
        upgrade.backup_path
    ));
    Ok(())
}

/// Go's upgradeSchemaWithSplit: the migrations, with the rows that the split moves to other files copied out first.
fn upgrade_with_split(
    fs: &Fs,
    home: &Connection,
    machine: &Connection,
    mirror: &mut Option<Connection>,
    mirror_path: &Path,
    upgrade: &mut SchemaUpgrade,
    log: Log<'_>,
) -> Result<()> {
    let path = upgrade.database_path.clone();
    let mut history = read_history(home).context(|| "getting schema version".to_string())?;
    upgrade.from = history.recorded;
    let pending: Vec<i64> = history.pending(upgrade.to).map(|m| m.version).collect();
    if pending.is_empty() {
        return Ok(());
    }
    migrations::back_up_before_upgrade(fs, home, &path, &history, upgrade, log)?;
    let needs_split = pending.contains(&SPLIT_STORAGE_VERSION);
    let export_disabled_plugins = || {
        if pending.contains(&MOVE_DISABLED_PLUGINS_VERSION) {
            machine_db::export_disabled_plugins(home, machine)
                .context(|| "exporting disabled_plugins to machine.db".to_string())
        } else {
            Ok(())
        }
    };
    if !needs_split {
        export_disabled_plugins()?;
        return apply_pending(home, &history, upgrade.to, log);
    }
    let before_split = SPLIT_STORAGE_VERSION - 1;
    if history.pending(before_split).next().is_some() {
        apply_pending(home, &history, before_split, log)?;
        history = read_history(home)
            .context(|| "re-reading schema version before storage split".to_string())?;
    }
    machine_db::export_from_legacy(home, machine)
        .context(|| "exporting machine.db during storage split".to_string())?;
    export_disabled_plugins()?;
    let has_mirror = mirror_db::has_legacy_rows(home)
        .context(|| "checking copied rows during storage split".to_string())?;
    if has_mirror {
        let opened = mirror_db::open(fs, mirror_path, log)
            .context(|| "opening mirror.db during storage split".to_string())?;
        mirror_db::export_from_legacy(home, mirror.insert(opened))
            .context(|| "exporting mirror.db during storage split".to_string())?;
    }
    apply_pending(home, &history, upgrade.to, log)
}

/// Go's openUpgradedStore: what the daemon opens its folder with. It splits, creates and migrates as needed.
pub fn open_upgraded_store(
    fs: &Fs,
    path: &Path,
    log: Log<'_>,
) -> std::result::Result<OpenStore, OpenFailure> {
    let split_from_legacy = migrate_legacy_single_database(fs, path, log)?;
    let mut upgrade = SchemaUpgrade::of(path);
    match open_and_upgrade(fs, path, &mut upgrade, log) {
        Ok((home, machine, mirror)) => Ok(OpenStore {
            home,
            machine,
            mirror,
            upgrade: split_from_legacy.unwrap_or(upgrade),
        }),
        Err(error) => Err(OpenFailure {
            upgrade: split_from_legacy.unwrap_or(upgrade),
            error,
        }),
    }
}

fn open_and_upgrade(
    fs: &Fs,
    path: &Path,
    upgrade: &mut SchemaUpgrade,
    log: Log<'_>,
) -> Result<(Connection, Connection, Option<Connection>)> {
    migrations::check_schema(fs, path)?;
    let machine = machine_db::open(fs, &machine_db::path_beside(path), log)?;
    let identity = machine_db::read_identity(&machine)?;
    let mut home = sqlite::open_sqlite(fs, path)?;
    let mirror_path = mirror_db::path_beside(path);
    let mut mirror = None;
    if sqlite::is_empty_database(&home)? {
        let (id, name) = identity
            .as_ref()
            .map(|own| (own.id.lossy(), own.name.lossy()))
            .unwrap_or_default();
        schema_image::copy_migrated_schema_with_identity(fs, &mut home, &id, &name, log)?;
    }
    upgrade_with_split(fs, &home, &machine, &mut mirror, &mirror_path, upgrade, log)?;
    if identity.is_none()
        && let Some(own) = machine_db::home_self_identity(&home)?
    {
        machine_db::seed_identity(&machine, &own)?;
    }
    if mirror.is_none() && !in_memory(path) && file_exists(fs, &mirror_path) {
        mirror = Some(mirror_db::open(fs, &mirror_path, log)?);
    }
    Ok((home, machine, mirror))
}

/// For a command beside the daemon, which upgrades nothing.
pub fn open_current_store(fs: &Fs, path: &Path, log: Log<'_>) -> Result<OpenStore> {
    let home = migrations::open_current_db(fs, path)?;
    let machine = machine_db::open(fs, &machine_db::path_beside(path), log)?;
    let mirror_path = mirror_db::path_beside(path);
    let mirror = (!in_memory(path) && file_exists(fs, &mirror_path))
        .then(|| mirror_db::open(fs, &mirror_path, log))
        .transpose()?;
    Ok(OpenStore {
        home,
        machine,
        mirror,
        upgrade: SchemaUpgrade {
            database_path: path.to_path_buf(),
            from: latest_schema_version(),
            to: latest_schema_version(),
            backup_path: String::new(),
        },
    })
}
