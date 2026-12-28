use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use attn_rt::db;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;

use super::Log;
use super::convert::{FILE_NAME, UNCONVERTED, still_in_logs};
use super::kernel::{SESSION, session_folder};
use crate::Error;

const UNFINISHED_BACKUP_NAME: &str = "unfinished-chat-sessions-backup";

impl Log {
    /// Copies every chat into a new folder at that path, and says of each that it could not copy why. Reads through
    /// connections of its own, so a long copy keeps no chat from its work.
    pub async fn backup_to(&self, path: &str) -> Result<Vec<String>, Error> {
        let (from, path) = (session_folder(&self.0.dir), path.to_string());
        files::run(move |fs| copy(fs, &from, &path)).await
    }
}

/// Whether the folder has chats, in sessions or still in the chat log.
pub fn is_there(fs: &Fs, dir: &str) -> bool {
    let log = filepath::join(&[dir, FILE_NAME]);
    fs.metadata(session_folder(dir)).is_ok() || fs.metadata(log).is_ok()
}

fn copy(fs: &Fs, from: &str, path: &str) -> Result<Vec<String>, Error> {
    let unfinished = filepath::join(&[&filepath::dir(path), UNFINISHED_BACKUP_NAME]);
    let _ = fs.remove_dir_all(&unfinished);
    fs.create_dir_all(&unfinished, 0o700)?;
    let mut failed = Vec::new();
    let logs: BTreeSet<String> = still_in_logs(fs, from)?.into_values().collect();
    for file in fs.list(from)? {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let to = filepath::join(&[&unfinished, &name]);
        let copied = match &*name {
            name if name.ends_with(SESSION) || logs.contains(name) => copy_database(fs, &file, &to),
            name if name.ends_with(UNCONVERTED) => copy_file(fs, &file, &to),
            _ => continue,
        };
        if let Err(err) = copied {
            let _ = fs.remove_file(&to);
            let was_removed = fs.metadata(&file).is_err();
            if !was_removed {
                failed.push(format!("{name}: {err}"));
            }
        }
    }
    fs.rename(&unfinished, path)?;
    Ok(failed)
}

fn copy_database(fs: &Fs, from: &Path, to: &str) -> Result<(), Error> {
    db::connect_read_only(fs, from)?.execute("VACUUM INTO ?", [to])?;
    let private = std::fs::Permissions::from_mode(0o600);
    Ok(fs.set_permissions(to, private)?)
}

fn copy_file(fs: &Fs, from: &Path, to: &str) -> Result<(), Error> {
    Ok(fs.write(to, fs.read(from)?, 0o600)?)
}
