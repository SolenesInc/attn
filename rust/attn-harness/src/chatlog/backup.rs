use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use attn_rt::db;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;

use super::Log;
use crate::Error;

/// The chat log's file, beside attn.db.
pub const FILE_NAME: &str = "chatlog.db";

const UNFINISHED_BACKUP_NAME: &str = "unfinished-chatlog-backup";

impl Log {
    /// Reads through a connection of its own, so a long copy keeps no reader of the log from its work.
    pub async fn backup_to(&self, path: &str) -> Result<(), Error> {
        let (from, path) = (self.path().to_string(), path.to_string());
        files::run(move |fs| snapshot(fs, &from, &path)).await
    }
}

/// Copies a log that no one need have open.
pub fn snapshot(fs: &Fs, from: &str, path: &str) -> Result<(), Error> {
    let db = db::connect_read_only(fs, Path::new(from))?;
    let unfinished = filepath::join(&[&filepath::dir(path), UNFINISHED_BACKUP_NAME]);
    let _ = fs.remove_file(&unfinished);
    let copied = db
        .execute("VACUUM INTO ?", [&unfinished])
        .map_err(Error::from)
        .and_then(|_| {
            let private = std::fs::Permissions::from_mode(0o600);
            Ok(fs.set_permissions(&unfinished, private)?)
        });
    if copied.is_err() {
        let _ = fs.remove_file(&unfinished);
        return copied;
    }
    Ok(fs.rename(&unfinished, path)?)
}
