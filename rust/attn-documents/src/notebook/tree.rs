use std::io::{self, ErrorKind};

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;

/// What stands at a path, its links not followed.
pub struct Seen<'a> {
    pub path: &'a str,
    pub is_dir: bool,
}

/// Shows the root and what it holds, except folders whose names start with a dot. Below the root, it passes over what it
/// may not read and what has gone.
pub fn walk(fs: &Fs, root: &str, see: &mut dyn FnMut(Seen<'_>)) -> Result<(), PathError> {
    let is_dir = match fs.symlink_metadata(root) {
        Ok(info) => info.is_dir(),
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(PathError::new("lstat", root, err)),
    };
    see(Seen { path: root, is_dir });
    if !is_dir {
        return Ok(());
    }
    match entries(fs, root) {
        Ok(entries) => walk_entries(fs, entries, see),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(PathError::new("open", root, err)),
    }
}

struct Entry {
    path: String,
    is_dir: bool,
}

/// Holds no folder open, however deep the walk goes from here.
fn entries(fs: &Fs, folder: &str) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in fs.read_dir(folder)? {
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(is_dir && name.starts_with('.')) {
            entries.push(Entry {
                path: filepath::join(&[folder, &name]),
                is_dir,
            });
        }
    }
    Ok(entries)
}

fn walk_entries(
    fs: &Fs,
    entries_here: Vec<Entry>,
    see: &mut dyn FnMut(Seen<'_>),
) -> Result<(), PathError> {
    for Entry { path, is_dir } in entries_here {
        see(Seen {
            path: &path,
            is_dir,
        });
        if !is_dir {
            continue;
        }
        match entries(fs, &path) {
            Ok(entries) => walk_entries(fs, entries, see)?,
            Err(err) if passes_over(err.kind()) => {}
            Err(err) => return Err(PathError::new("open", &path, err)),
        }
    }
    Ok(())
}

fn passes_over(err: ErrorKind) -> bool {
    matches!(err, ErrorKind::NotFound | ErrorKind::PermissionDenied)
}
