//! Go's internal/store/migration_1797985168201440_drop_stored_views.go.

use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use attn_foundation::config;
use attn_markdown::nested::deep;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use rusqlite::Connection;

use crate::Log;
use crate::documents::table_name;
use crate::error::{Context, Result};
use crate::scan;

pub(super) fn apply(tx: &Connection, log: Log<'_>) -> Result<()> {
    for table in [
        "view_files",
        "view_versions",
        "views",
        "view_started",
        "view_drafts",
        "view_sends",
    ] {
        tx.execute_batch(&[r#"DROP TABLE IF EXISTS "#, table].concat())
            .context(|| format!("drop {table}"))?;
    }
    drop_view_documents(tx)?;
    tx.execute_batch(r#"UPDATE attachments SET state = 'discarded' WHERE owner_kind = 'view'"#)
        .context(|| "discard the files of views".to_string())?;
    let database = scan::one_row(
        tx,
        r#"SELECT file FROM pragma_database_list WHERE name = 'main'"#,
        [],
        |row| scan::text(row, 0),
    )
    .context(|| "find the database file".to_string())?;
    #[expect(
        clippy::disallowed_methods,
        reason = "schema migration runs on the database worker thread"
    )]
    attn_rt::files::here(|fs| remove_view_folders(fs, &database.lossy(), log));
    Ok(())
}

fn remove_view_folders(fs: &Fs, database: &str, log: Log<'_>) {
    if !in_data_dir(fs, database) {
        return;
    }
    for name in ["views", "view-values"] {
        let folder = filepath::join(&[&config::data_dir(), name]);
        if let Err(err) = remove_all(fs, Path::new(&folder)) {
            log(format!(
                "[store] the folder {folder} stays, remove it by hand: {}",
                os_error(&err)
            ));
        }
    }
}

/// Go's os.RemoveAll: what cannot be removed stays, the rest goes, and the first failure is told.
fn remove_all(fs: &Fs, path: &Path) -> io::Result<()> {
    let removed = fs
        .symlink_metadata(path)
        .and_then(|found| match found.is_dir() {
            true => {
                let entries = fs.read_dir(path)?;
                let below = entries
                    .iter()
                    .map(|entry| deep(|| remove_all(fs, &entry.path())))
                    .fold(Ok(()), io::Result::and);
                below.and(fs.remove_dir(path))
            }
            false => fs.remove_file(path),
        });
    match removed {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn drop_view_documents(tx: &Connection) -> Result<()> {
    let finding = || "find the documents of views".to_string();
    let mut statement = tx
        .prepare(r#"SELECT id FROM document_collections WHERE namespace GLOB 'views/*'"#)
        .context(finding)?;
    let mut rows = statement.query([]).context(finding)?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next()? {
        ids.push(scan::int64(row, 0)?);
    }
    drop(rows);
    for id in ids {
        for statement in [
            [r#"DROP TABLE IF EXISTS "#, &table_name(id), r#"_text"#].concat(),
            [r#"DROP TABLE IF EXISTS "#, &table_name(id)].concat(),
            format!("DELETE FROM document_collections WHERE id = {id}"),
        ] {
            tx.execute_batch(&statement)
                .context(|| "drop the documents of views".to_string())?;
        }
    }
    Ok(())
}

fn in_data_dir(fs: &Fs, database: &str) -> bool {
    if database.is_empty() {
        return false;
    }
    let Ok(folder) = fs.metadata(filepath::dir(database)) else {
        return false;
    };
    fs.metadata(config::data_dir())
        .is_ok_and(|data| (data.dev(), data.ino()) == (folder.dev(), folder.ino()))
}
