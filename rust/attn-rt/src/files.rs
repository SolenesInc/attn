use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io::Result;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// Every file call goes through it. It is handed out only on a thread that may block, so a worker of the runtime cannot
/// make one.
pub struct Fs(());

/// Runs on a thread of its own and, once started, to its end, whether or not the caller still waits.
#[allow(clippy::disallowed_methods)]
pub async fn run<T: Send + 'static>(work: impl FnOnce(&Fs) -> T + Send + 'static) -> T {
    let running = crate::panics::running_job();
    match tokio::task::spawn_blocking(move || crate::panics::carrying(running, || work(&Fs(()))))
        .await
    {
        Ok(done) => done,
        Err(_) => std::future::pending().await,
    }
}

/// For a thread that may block: the one that starts the process, a database's, or one of the caller's own.
pub fn here<T>(work: impl FnOnce(&Fs) -> T) -> T {
    work(&Fs(()))
}

#[allow(clippy::disallowed_methods)]
impl Fs {
    pub fn open(&self, how: &OpenOptions, path: impl AsRef<Path>) -> Result<File> {
        how.open(path)
    }

    pub fn read(&self, path: impl AsRef<Path>) -> Result<Vec<u8>> {
        std::fs::read(path)
    }

    pub fn read_to_string(&self, path: impl AsRef<Path>) -> Result<String> {
        std::fs::read_to_string(path)
    }

    /// Go's os.WriteFile: the mode applies when the file is created.
    pub fn write(
        &self,
        path: impl AsRef<Path>,
        content: impl AsRef<[u8]>,
        mode: u32,
    ) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(path)?
            .write_all(content.as_ref())
    }

    pub fn metadata(&self, path: impl AsRef<Path>) -> Result<Metadata> {
        std::fs::metadata(path)
    }

    pub fn symlink_metadata(&self, path: impl AsRef<Path>) -> Result<Metadata> {
        std::fs::symlink_metadata(path)
    }

    pub fn canonicalize(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    pub fn set_permissions(&self, path: impl AsRef<Path>, permissions: Permissions) -> Result<()> {
        std::fs::set_permissions(path, permissions)
    }

    pub fn rename(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        std::fs::rename(from, to)
    }

    pub fn remove_file(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::remove_file(path)
    }

    pub fn remove_dir_all(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::remove_dir_all(path)
    }

    pub fn create_dir(&self, path: impl AsRef<Path>, mode: u32) -> Result<()> {
        std::fs::DirBuilder::new().mode(mode).create(path)
    }

    pub fn create_dir_all(&self, path: impl AsRef<Path>, mode: u32) -> Result<()> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(mode)
            .create(path)
    }

    pub fn list(&self, dir: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
        Ok(std::fs::read_dir(dir)?
            .flatten()
            .map(|entry| entry.path())
            .collect())
    }
}
