//! File calls with the errors that Go's os package gives.

use std::fs::Metadata;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};

pub fn is_missing(err: &PathError) -> bool {
    err.err.kind() == ErrorKind::NotFound
}

pub fn stat(fs: &Fs, path: &str) -> Result<Metadata, PathError> {
    fs.metadata(path)
        .map_err(|err| PathError::new("stat", path, err))
}

pub fn lstat(fs: &Fs, path: &str) -> Result<Metadata, PathError> {
    fs.symlink_metadata(path)
        .map_err(|err| PathError::new("lstat", path, err))
}

pub fn read_dir(fs: &Fs, path: &str) -> Result<Vec<std::fs::DirEntry>, PathError> {
    fs.read_dir(path)
        .map_err(|err| PathError::new("open", path, err))
}

pub fn read(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    read_up_to(fs, path, u64::MAX)
}

pub fn read_up_to(fs: &Fs, path: &str, limit: u64) -> Result<Vec<u8>, PathError> {
    let mut how = std::fs::OpenOptions::new();
    let opened = fs.open(how.read(true), path);
    let opened = opened.map_err(|err| PathError::new("open", path, err))?;
    let mut content = Vec::new();
    match opened.take(limit).read_to_end(&mut content) {
        Ok(_) => Ok(content),
        Err(err) => Err(PathError::new("read", path, err)),
    }
}

/// The mode applies when the file is created.
pub fn write(fs: &Fs, path: &str, content: &[u8], mode: u32) -> Result<(), PathError> {
    let mut how = std::fs::OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(mode);
    let mut opened = fs
        .open(&how, path)
        .map_err(|err| PathError::new("open", path, err))?;
    let written = opened.write_all(content);
    let closed = files::close(opened);
    written.map_err(|err| PathError::new("write", path, err))?;
    closed.map_err(|err| PathError::new("close", path, err))
}

pub enum Mode {
    /// Less what the process's umask takes away.
    New(u32),
    Exactly(u32),
}

/// Puts the content in the place of the file at once, so no reader ever sees half of it.
#[expect(
    clippy::disallowed_methods,
    reason = "it only makes the name of a file unlike any other"
)]
pub fn write_whole(fs: &Fs, path: &str, content: &[u8], mode: Mode) -> Result<(), String> {
    let staged = filepath::join(&[
        &filepath::dir(path),
        &format!(
            ".{}.tmp.{}.{}",
            filepath::base(path),
            std::process::id(),
            nanos(SystemTime::now())
        ),
    ]);
    let written = write_with_mode(fs, &staged, content, mode).and_then(|()| {
        fs.rename(&staged, path)
            .map_err(|err| format!("rename {staged} {path}: {}", os_error(&err)))
    });
    if written.is_err() {
        let _ = fs.remove_file(&staged);
    }
    written
}

fn write_with_mode(fs: &Fs, path: &str, content: &[u8], mode: Mode) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let (Mode::New(bits) | Mode::Exactly(bits)) = mode;
    write(fs, path, content, bits).map_err(|err| err.to_string())?;
    if matches!(mode, Mode::New(_)) {
        return Ok(());
    }
    fs.set_permissions(path, PermissionsExt::from_mode(bits))
        .map_err(|err| PathError::new("chmod", path, err).to_string())
}

/// Nanoseconds since 1970, below zero before it.
pub fn nanos(at: SystemTime) -> i128 {
    let nanos = |after: std::time::Duration| i128::try_from(after.as_nanos()).unwrap_or(i128::MAX);
    match at.duration_since(UNIX_EPOCH) {
        Ok(after) => nanos(after),
        Err(before) => -nanos(before.duration()),
    }
}
