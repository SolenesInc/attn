use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;

/// Whether anything is at the path, a link that leads nowhere included.
pub fn is_there(fs: &Fs, path: &str) -> bool {
    fs.symlink_metadata(path).is_ok()
}

pub fn at(op: &'static str, path: &str) -> impl FnOnce(std::io::Error) -> String {
    let path = path.to_string();
    move |err| PathError::new(op, &path, err).to_string()
}

/// Writes the file for its owner alone, or fills the one that is there.
pub fn write_private(fs: &Fs, path: &str, content: &[u8]) -> Result<(), String> {
    let mut how = OpenOptions::new();
    how.create(true).write(true).truncate(true).mode(0o600);
    let mut file = fs.open(&how, path).map_err(at("open", path))?;
    file.write_all(content).map_err(at("write", path))?;
    files::close(file).map_err(at("close", path))
}
