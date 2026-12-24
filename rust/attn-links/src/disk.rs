//! Files read and written whole, whose errors are Go's words for the step that failed.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use sha2::{Digest, Sha256};

pub(crate) fn open(fs: &Fs, path: &str) -> Result<File, String> {
    let opened = fs.open(OpenOptions::new().read(true), path);
    opened.map_err(|err| PathError::new("open", path, err).to_string())
}

pub(crate) fn write(fs: &Fs, path: &str, content: &[u8], mode: u32) -> Result<(), String> {
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(mode);
    let opened = fs.open(&how, path);
    let mut file = opened.map_err(|err| PathError::new("open", path, err).to_string())?;
    let written = file.write_all(content);
    let written = written.map_err(|err| PathError::new("write", path, err).to_string());
    let closed = close(file, path);
    written.and(closed)
}

pub(crate) fn close(file: File, path: &str) -> Result<(), String> {
    files::close(file).map_err(|err| PathError::new("close", path, err).to_string())
}

pub(crate) fn stat(fs: &Fs, path: &str) -> Result<std::fs::Metadata, PathError> {
    let info = fs.metadata(path);
    info.map_err(|err| PathError::new("stat", path, err))
}

pub(crate) fn rename(fs: &Fs, from: &str, to: &str) -> Result<(), String> {
    let renamed = fs.rename(from, to);
    renamed.map_err(|err| format!("rename {from} {to}: {}", os_error(&err)))
}

/// Go's os.Remove, with nothing wrong when there is nothing.
pub(crate) fn remove(fs: &Fs, path: &str) -> Result<(), PathError> {
    match fs.remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(PathError::new("remove", path, err)),
        _ => Ok(()),
    }
}

/// Go's os.RemoveAll.
pub(crate) fn remove_all(fs: &Fs, path: &str) -> Result<(), String> {
    let removed = match fs.symlink_metadata(path) {
        Ok(info) if !info.is_dir() => fs.remove_file(path),
        _ => fs.remove_dir_all(path),
    };
    match removed {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            Err(PathError::new("unlinkat", path, err).to_string())
        }
        _ => Ok(()),
    }
}

pub(crate) fn hex(sum: impl AsRef<[u8]>) -> String {
    let bytes = sum.as_ref().iter();
    bytes.map(|byte| format!("{byte:02x}")).collect()
}

/// The length and the SHA-256 of what is left of a file.
pub(crate) fn digest(file: &mut File) -> std::io::Result<(u64, String)> {
    let (mut hash, mut size) = (Sha256::new(), 0);
    let mut chunk = vec![0; 1 << 20];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok((size, hex(hash.finalize()))),
            Ok(count) => {
                hash.update(&chunk[..count]);
                size += count as u64;
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
}
