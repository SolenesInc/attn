//! Go's internal/store/backup.go. `BackupNow` is the store's: it calls `take`.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use attn_foundation::crashpoint;
use attn_rt::db;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::{clock, golang};
use rusqlite::Connection;
use rusqlite::backup::{Backup, StepResult};

use crate::error::{Context, Error, Result, path_error, rename_error};
use crate::scan::Text;
use crate::sqlite;
use crate::sqlite::parent;

const NAME_PREFIX: &str = "attn-";
const NAME_SUFFIX: &str = ".db";
const CHAT_LOG_PREFIX: &str = "chatlog-";
const CHAT_SESSIONS_PREFIX: &str = "chat-sessions-";
const PREMIGRATION_KEEP: usize = 5;
const PREMIGRATION_PREFIX: &str = "attn-premigration-";
const STAMP_LENGTH: usize = "20060102-150405".len();
/// The name under which a backup is written before it gets its own.
pub const UNFINISHED_NAME: &str = "unfinished-backup";

fn set_mode(fs: &Fs, path: &Path, mode: u32) -> std::io::Result<()> {
    fs.set_permissions(path, std::fs::Permissions::from_mode(mode))
}

pub fn remove_unfinished(fs: &Fs, path: &Path) {
    let _ = fs.remove_file(path);
    let _ = fs.remove_file(crate::storage_split::suffixed(path, "-journal"));
}

/// What `source` sees, as a database of its own that only the user reads.
pub fn copy_to_file(fs: &Fs, source: &Connection, target: &Path) -> Result<()> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true).write(true).create(true).truncate(true);
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
    fs.open(&how, target)
        .map_err(|err| path_error("open", target, &err))?;
    set_mode(fs, target, 0o600).map_err(|err| path_error("chmod", target, &err))?;
    let mut destination = db::connect_as_it_is(fs, target)?;
    copy_database(source, &mut destination)?;
    destination.close().map_err(|(_, err)| err)?;
    set_mode(fs, target, 0o600).map_err(|err| path_error("chmod", target, &err))
}

/// Every page in one step. Go takes a step that found the database busy for done, and leaves a part of a copy.
pub fn copy_database(source: &Connection, destination: &mut Connection) -> Result<()> {
    let backup = Backup::new(source, destination)?;
    match backup.step(-1)? {
        StepResult::Done => Ok(()),
        _ => Err(Error::new("database is locked")),
    }
}

fn remove(fs: &Fs, path: &Path) -> std::io::Result<()> {
    match fs.remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => fs.remove_dir(path).map_err(|_| err),
        removed => removed,
    }
}

/// The newest `keep` rotating backups stay, and each with its chats.
pub fn prune(fs: &Fs, dir: &Path, keep: usize, protected: &HashSet<PathBuf>) -> Result<()> {
    let names = rotating(fs, dir)?;
    let mut first = None;
    for name in &names[..names.len().saturating_sub(keep)] {
        let path = PathBuf::from(filepath::join(&[&dir.to_string_lossy(), name]));
        if protected.contains(&path) {
            continue;
        }
        if let Err(err) = remove(fs, &path) {
            first.get_or_insert_with(|| {
                path_error("remove", &path, &err).context(format!("remove {name}"))
            });
            continue;
        }
        let log = chat_log_backup(&path).map(|log| (remove(fs, &log), log));
        let chats = chat_sessions_backup(&path).map(|chats| (fs.remove_dir_all(&chats), chats));
        for (removed, chats) in log.into_iter().chain(chats) {
            if let Err(err) = removed
                && err.kind() != ErrorKind::NotFound
            {
                first.get_or_insert_with(|| {
                    path_error("remove", &chats, &err)
                        .context(format!("remove the chats taken with {name}"))
                });
            }
        }
    }
    first.map_or(Ok(()), Err)
}

fn moment_of(backup: &Path) -> Option<&str> {
    let name = backup.file_name()?.to_str()?;
    parse_rotating(name)?;
    name.strip_prefix(NAME_PREFIX)?.strip_suffix(NAME_SUFFIX)
}

fn beside(backup: &Path, name: &str) -> PathBuf {
    PathBuf::from(filepath::join(&[&parent(backup).to_string_lossy(), name]))
}

/// The folder of chats taken with a rotating backup; none for any other file.
pub fn chat_sessions_backup(backup: &Path) -> Option<PathBuf> {
    let taken = moment_of(backup)?;
    Some(beside(backup, &format!("{CHAT_SESSIONS_PREFIX}{taken}")))
}

/// The chat log that an earlier attn took with a rotating backup.
pub fn chat_log_backup(backup: &Path) -> Option<PathBuf> {
    let taken = moment_of(backup)?;
    let name = format!("{CHAT_LOG_PREFIX}{taken}{NAME_SUFFIX}");
    Some(beside(backup, &name))
}

/// Go's time.Parse of "20060102-150405".
fn valid_stamp(stamp: &[u8]) -> bool {
    if stamp.len() != STAMP_LENGTH
        || !stamp.iter().enumerate().all(|(at, byte)| {
            if at == 8 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let number = |from: usize, to: usize| {
        stamp[from..to]
            .iter()
            .fold(0u32, |n, digit| n * 10 + u32::from(digit - b'0'))
    };
    let (year, month, day) = (number(0, 4), number(4, 6), number(6, 8));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(leap),
        _ => return false,
    };
    (1..=days).contains(&day) && number(9, 11) < 24 && number(11, 13) < 60 && number(13, 15) < 60
}

fn stamp(at: SystemTime) -> String {
    let at = golang::civil_utc(at);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        at.year, at.month, at.day, at.hour, at.minute, at.second
    )
}

/// The folder of a database's backups.
pub fn directory_for(database: &Path) -> PathBuf {
    PathBuf::from(filepath::join(&[
        &parent(database).to_string_lossy(),
        "backups",
    ]))
}

fn make_private_dir(fs: &Fs, dir: &Path) -> Result<()> {
    sqlite::make_dir(fs, dir).context(|| format!("create dir {}", dir.display()))?;
    set_mode(fs, dir, 0o700)
        .map_err(|err| path_error("chmod", dir, &err))
        .context(|| format!("chmod dir {}", dir.display()))
}

pub fn premigration_keep() -> usize {
    PREMIGRATION_KEEP
}

/// Go's backupPreMigration.
pub fn before_migration(
    fs: &Fs,
    conn: &Connection,
    database: &Path,
    version: i64,
) -> Result<PathBuf> {
    let dir = directory_for(database);
    make_private_dir(fs, &dir)?;
    let stamp = stamp(clock::process().wall());
    let mut target = dir.join(format!(
        "{PREMIGRATION_PREFIX}{version}-{stamp}{NAME_SUFFIX}"
    ));
    let mut attempt = 2;
    loop {
        match fs.metadata(&target) {
            Err(err) if err.kind() == ErrorKind::NotFound => break,
            Err(err) => {
                return Err(path_error("stat", &target, &err)
                    .context(format!("stat target {}", target.display())));
            }
            Ok(_) => {}
        }
        target = dir.join(format!(
            "{PREMIGRATION_PREFIX}{version}.{attempt}-{stamp}{NAME_SUFFIX}"
        ));
        attempt += 1;
    }
    conn.execute(
        "VACUUM INTO ?",
        [Text(target.as_os_str().as_bytes().to_vec())],
    )
    .context(|| format!("vacuum into {}", target.display()))?;
    if let Err(err) = set_mode(fs, &target, 0o600) {
        let _ = fs.remove_file(&target);
        return Err(
            path_error("chmod", &target, &err).context(format!("chmod {}", target.display()))
        );
    }
    Ok(target)
}

fn files_in(fs: &Fs, dir: &Path) -> Result<Vec<String>> {
    let entries = fs
        .read_dir(dir)
        .map_err(|err| path_error("open", dir, &err))
        .context(|| format!("read dir {}", dir.display()))?;
    Ok(entries
        .into_iter()
        .filter(|entry| !entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect())
}

pub fn prune_premigration(
    fs: &Fs,
    dir: &Path,
    keep: usize,
    protected: &HashSet<PathBuf>,
) -> Result<()> {
    let mut snapshots: Vec<(Vec<u8>, String)> = files_in(fs, dir)?
        .into_iter()
        .filter_map(|name| {
            let stem = name
                .strip_prefix(PREMIGRATION_PREFIX)
                .and(name.strip_suffix(NAME_SUFFIX))?;
            let taken = stem
                .as_bytes()
                .get(stem.len().checked_sub(STAMP_LENGTH)?..)?;
            valid_stamp(taken).then(|| (taken.to_vec(), name.clone()))
        })
        .collect();
    snapshots.sort_by(|a, b| a.0.cmp(&b.0));
    let mut first = None;
    for (_, name) in &snapshots[..snapshots.len().saturating_sub(keep)] {
        let path = PathBuf::from(filepath::join(&[&dir.to_string_lossy(), name]));
        if protected.contains(&path) {
            continue;
        }
        if let Err(err) = remove(fs, &path) {
            first.get_or_insert_with(|| {
                path_error("remove", &path, &err).context(format!("remove {name}"))
            });
        }
    }
    first.map_or(Ok(()), Err)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Rotating {
    taken: String,
    number: i64,
}

impl Rotating {
    fn name(&self) -> String {
        match self.number {
            1 => format!("{NAME_PREFIX}{}{NAME_SUFFIX}", self.taken),
            number => format!("{NAME_PREFIX}{}-{number}{NAME_SUFFIX}", self.taken),
        }
    }
}

fn parse_rotating(name: &str) -> Option<Rotating> {
    let stem = name.strip_prefix(NAME_PREFIX)?.strip_suffix(NAME_SUFFIX)?;
    let (taken, rest) = (stem.get(..STAMP_LENGTH)?, stem.get(STAMP_LENGTH..)?);
    if !valid_stamp(taken.as_bytes()) {
        return None;
    }
    let number = match rest {
        "" => 1,
        rest => {
            let digits = rest.strip_prefix('-')?;
            let number: i64 = digits.parse().ok()?;
            (number >= 2 && number.to_string() == digits).then_some(number)?
        }
    };
    Some(Rotating {
        taken: taken.to_string(),
        number,
    })
}

fn list_rotating(fs: &Fs, dir: &Path) -> Result<Vec<Rotating>> {
    let mut backups: Vec<Rotating> = files_in(fs, dir)?
        .iter()
        .filter_map(|name| parse_rotating(name))
        .collect();
    backups.sort();
    Ok(backups)
}

/// The names, oldest first.
pub fn rotating(fs: &Fs, dir: &Path) -> Result<Vec<String>> {
    Ok(list_rotating(fs, dir)?.iter().map(Rotating::name).collect())
}

/// What `source` sees, in `dir` under the name of the moment. The name is there only when the copy is whole.
pub fn take(fs: &Fs, source: &Connection, dir: &Path, at: SystemTime) -> Result<PathBuf> {
    make_private_dir(fs, dir)?;
    let taken = stamp(at);
    let mut existing = list_rotating(fs, dir)?.into_iter();
    let last = existing.rfind(|backup| backup.taken == taken);
    let number = last.map_or(1, |last| last.number.wrapping_add(1));
    let within = |name: &str| {
        let joined = |dir| PathBuf::from(filepath::join(&[dir, name]));
        dir.to_str().map_or_else(|| dir.join(name), joined)
    };
    let target = within(&Rotating { taken, number }.name());
    let unfinished = within(UNFINISHED_NAME);
    remove_unfinished(fs, &unfinished);
    let copied = copy_to_file(fs, source, &unfinished)
        .context(|| format!("copy into {}", unfinished.display()));
    let named = copied.and_then(|()| {
        crashpoint::at_blocking("database-backup-copied-unnamed");
        fs.rename(&unfinished, &target)
            .map_err(|err| rename_error(&unfinished, &target, &err))
    });
    if let Err(err) = named {
        remove_unfinished(fs, &unfinished);
        return Err(err);
    }
    Ok(target)
}
