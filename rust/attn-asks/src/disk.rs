//! File operations whose errors name the step that failed, as Go's os package words them.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;

use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;

pub(crate) fn read(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    let mut file = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(|err| PathError::new("open", path, err))?;
    let mut content = Vec::new();
    file.read_to_end(&mut content)
        .map_err(|err| PathError::new("read", path, err))?;
    Ok(content)
}

/// A file that it makes is the user's alone.
pub(crate) fn write(fs: &Fs, path: &str, content: impl AsRef<[u8]>) -> Result<(), PathError> {
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(0o600);
    let mut file = fs
        .open(&how, path)
        .map_err(|err| PathError::new("open", path, err))?;
    file.write_all(content.as_ref())
        .map_err(|err| PathError::new("write", path, err))
}

/// The folders that it makes are the user's alone.
pub(crate) fn create_dir_all(fs: &Fs, path: &str) -> Result<(), PathError> {
    fs.create_dir_all(path, 0o700)
        .map_err(|err| PathError::new("mkdir", path, err))
}

pub(crate) fn rename(fs: &Fs, from: &str, to: &str) -> Result<(), PathError> {
    fs.rename(from, to)
        .map_err(|err| PathError::new("rename", &format!("{from} {to}"), err))
}

pub(crate) fn remove_if_exists(fs: &Fs, path: &str) -> Result<(), PathError> {
    match fs.remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(PathError::new("remove", path, err)),
        _ => Ok(()),
    }
}

pub(crate) fn remove_all(fs: &Fs, dir: &str) -> Result<(), PathError> {
    match fs.remove_dir_all(dir) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(PathError::new("unlinkat", dir, err)),
        _ => Ok(()),
    }
}

/// Whether anything is there, also a link to nothing.
pub(crate) fn exists(fs: &Fs, path: &str) -> bool {
    fs.symlink_metadata(path).is_ok()
}
