use std::io::{self, ErrorKind, Write};
use std::path::PathBuf;

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_rt::random;

use crate::Error;

/// A file or a folder for the time of one call. Dropping it removes it.
#[derive(Debug)]
pub struct Scratch(String);

impl Scratch {
    pub async fn dir(prefix: &'static str) -> Result<Scratch, Error> {
        let made = files::run(move |fs| {
            let above = temp_dir();
            let made = fs.create_temp_dir(&above, prefix);
            let failed = |err: io::Error| {
                let op = match err.kind() {
                    ErrorKind::NotFound => "stat",
                    _ => "mkdir",
                };
                PathError::new(op, &above.to_string_lossy(), err)
            };
            made.map(Scratch::at).map_err(failed)
        });
        Ok(made.await?)
    }

    pub(crate) async fn file(
        prefix: &'static str,
        suffix: &'static str,
        content: Vec<u8>,
    ) -> Result<Scratch, Error> {
        let made = files::run(move |fs| {
            let path = temp_dir().join(format!("{prefix}{}{suffix}", random::hex(8)));
            write_new(fs, &path, &content)
                .map_err(|err| PathError::new("open", &path.to_string_lossy(), err))
        });
        Ok(made.await?)
    }

    fn at(path: PathBuf) -> Scratch {
        let path = path.to_string_lossy();
        Scratch(filepath::abs(&path).unwrap_or_else(|_| path.into_owned()))
    }

    pub fn path(&self) -> &str {
        &self.0
    }

    /// Removes it now, and answers once it is gone.
    pub async fn remove(&self) {
        let path = self.0.clone();
        files::run(move |fs| remove(fs, &path)).await;
    }
}

fn remove(fs: &Fs, path: &str) {
    if fs.remove_file(path).is_err() {
        let _ = fs.remove_dir_all(path);
    }
}

fn write_new(fs: &Fs, path: &PathBuf, content: &[u8]) -> io::Result<Scratch> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut how = std::fs::OpenOptions::new();
    let mut file = fs.open(how.write(true).create_new(true).mode(0o600), path)?;
    let made = Scratch::at(path.clone());
    file.write_all(content)?;
    Ok(made)
}

/// Go's os.TempDir, for which an empty TMPDIR is none.
fn temp_dir() -> PathBuf {
    match std::env::var_os("TMPDIR") {
        Some(dir) if !dir.is_empty() => dir.into(),
        _ => "/tmp".into(),
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let path = std::mem::take(&mut self.0);
        drop(files::start(move |fs| remove(fs, &path)));
    }
}
