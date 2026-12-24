use std::collections::BTreeMap;
use std::fs::{DirEntry, File, Metadata, OpenOptions, Permissions};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::IntoRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::{Semaphore, oneshot};

/// Every file call goes through it. It is handed out only on a thread that may block, so a worker of the runtime cannot
/// make one.
pub struct Fs(());

/// Runs on a thread of its own and, once started, to its end, whether or not the caller still waits. For files in attn's
/// own folders: a path that a client names goes through `outside`.
pub async fn run<T: Send + 'static>(work: impl FnOnce(&Fs) -> T + Send + 'static) -> T {
    start(work).await
}

/// Go's os.TempDir, for which an empty TMPDIR is none.
pub fn temp_dir() -> PathBuf {
    match std::env::var_os("TMPDIR") {
        Some(dir) if !dir.is_empty() => dir.into(),
        _ => "/tmp".into(),
    }
}

/// `run` that starts at once, also when nothing awaits it, as for what a `Drop` cleans up. A thread that is none of the
/// runtime's may block, so there it runs in place.
#[allow(clippy::disallowed_methods)]
pub fn start<T: Send + 'static>(
    work: impl FnOnce(&Fs) -> T + Send + 'static,
) -> impl Future<Output = T> + Send {
    let started = match tokio::runtime::Handle::try_current() {
        Ok(runtime) => {
            let running = crate::panics::running_job();
            Ok(runtime.spawn_blocking(move || crate::panics::carrying(running, || work(&Fs(())))))
        }
        Err(_) => Err(work(&Fs(()))),
    };
    async move {
        match started {
            Err(done) => done,
            Ok(started) => match started.await {
                Ok(done) => done,
                Err(_) => std::future::pending().await,
            },
        }
    }
}

/// How many threads `outside` has. Go refuses none and dies at 10,000. 1,000 blocked ones hold 10 MB (Linux, 2026-12-24).
pub const OUTSIDE: usize = 1_000;

static FREE: Semaphore = Semaphore::const_new(OUTSIDE);

/// For a path that a client names. It can lead to a disk that never answers, so the work gets a thread that nothing else
/// needs, and that no stop waits for. Like `run`, what has started goes on when the caller leaves.
pub async fn outside<T: Send + 'static>(work: impl FnOnce(&Fs) -> T + Send + 'static) -> T {
    let running = crate::panics::running_job();
    let free = FREE.acquire().await;
    let (hand_over, done) = oneshot::channel();
    on_own_thread(move || {
        let _taken = free;
        let _ = hand_over.send(crate::panics::carrying(running, || work(&Fs(()))));
    });
    match done.await {
        Ok(done) => done,
        Err(_) => std::future::pending().await,
    }
}

type Glance = Box<dyn FnOnce() + Send>;

struct Glances {
    waiting: BTreeMap<u64, Glance>,
    asked: u64,
    /// Whether a thread takes what waits.
    looking: bool,
}

static GLANCES: Mutex<Glances> = Mutex::new(Glances {
    waiting: BTreeMap::new(),
    asked: 0,
    looking: false,
});

/// Starting a thread and fifty stats on it take 0.11 ms, and 1.05 ms at most in 2,000 tries (Linux, 2026-12-24).
const GLANCE_WAIT: Duration = Duration::from_millis(20);

/// `outside` for a look that takes no time, such as the stat of a file that is polled. Looks share one thread, and one
/// that waits behind a disk that does not answer gets a thread of its own.
pub async fn glance<T: Send + 'static>(look: impl FnOnce(&Fs) -> T + Send + 'static) -> T {
    let running = crate::panics::running_job();
    let (hand_over, mut done) = oneshot::channel();
    let look: Glance = Box::new(move || {
        let _ = hand_over.send(crate::panics::carrying(running, || look(&Fs(()))));
    });
    let (asked, starts) = {
        let mut glances = GLANCES.lock();
        glances.asked += 1;
        let asked = glances.asked;
        glances.waiting.insert(asked, look);
        (asked, !std::mem::replace(&mut glances.looking, true))
    };
    if starts {
        on_own_thread(look_at_waiting);
    }
    let seen = match tokio::time::timeout(GLANCE_WAIT, &mut done).await {
        Ok(seen) => seen,
        Err(_) => {
            let waits = GLANCES.lock().waiting.remove(&asked);
            if let Some(look) = waits {
                outside(move |_| look()).await;
            }
            done.await
        }
    };
    match seen {
        Ok(seen) => seen,
        Err(_) => std::future::pending().await,
    }
}

fn look_at_waiting() {
    loop {
        let next = {
            let mut glances = GLANCES.lock();
            let next = glances.waiting.pop_first();
            glances.looking = next.is_some();
            next
        };
        match next {
            Some((_, look)) => look(),
            None => return,
        }
    }
}

/// For what `outside` opened and nobody uses any more: closing it can hang as well. It waits for no other work.
pub fn drop_outside(opened: impl Send + 'static) {
    clean_up_outside(move |_| drop(opened));
}

/// `outside` for what a `Drop` cleans up: it starts at once and waits for no other work.
pub fn clean_up_outside(work: impl FnOnce(&Fs) + Send + 'static) {
    on_own_thread(move || work(&Fs(())));
}

/// Go's File.Close, for a disk that tells only then that it could not keep what was written. Dropping a file hides that.
pub fn close(file: File) -> Result<()> {
    match unsafe { libc::close(file.into_raw_fd()) } {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

#[allow(clippy::disallowed_methods)]
fn on_own_thread(work: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("outside files".into())
        .spawn(work)
        .unwrap_or_else(|err| panic!("start a thread for files: {err}"));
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

    pub fn read_link(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        std::fs::read_link(path)
    }

    /// Go's os.CreateTemp: a new file that only its owner reads, named by the prefix and what follows it at random.
    pub fn create_temp(&self, dir: impl AsRef<Path>, prefix: &str) -> Result<(File, PathBuf)> {
        loop {
            let path = dir.as_ref().join(prefix.to_string() + &random_suffix());
            let mut how = OpenOptions::new();
            how.read(true).write(true).create_new(true).mode(0o600);
            match how.open(&path) {
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                made => return Ok((made?, path)),
            }
        }
    }

    pub fn symlink(&self, target: impl AsRef<Path>, link: impl AsRef<Path>) -> Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    /// Go's os.MkdirTemp: a new folder that only its owner enters, named by the prefix and what follows it at random.
    pub fn create_temp_dir(&self, dir: impl AsRef<Path>, prefix: &str) -> Result<PathBuf> {
        loop {
            let path = dir.as_ref().join(prefix.to_string() + &random_suffix());
            match self.create_dir(&path, 0o700) {
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                made => return made.map(|()| path),
            }
        }
    }

    /// Go's os.ReadDir: sorted by name, and an entry that cannot be read fails the whole folder.
    pub fn read_dir(&self, dir: impl AsRef<Path>) -> Result<Vec<DirEntry>> {
        let mut entries = std::fs::read_dir(dir)?.collect::<Result<Vec<_>>>()?;
        entries.sort_by_key(DirEntry::file_name);
        Ok(entries)
    }

    pub fn canonicalize(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    pub fn set_permissions(&self, path: impl AsRef<Path>, permissions: Permissions) -> Result<()> {
        std::fs::set_permissions(path, permissions)
    }

    /// As Go's os.Rename, which never puts anything in the place of a folder, not even of an empty one.
    pub fn rename(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        let (from, to) = (from.as_ref(), to.as_ref());
        if let Ok(there) = self.symlink_metadata(to)
            && there.is_dir()
        {
            let moved = self.symlink_metadata(from)?;
            let same = (moved.dev(), moved.ino()) == (there.dev(), there.ino());
            if from == to || !same {
                return Err(Error::from_raw_os_error(libc::EEXIST));
            }
        }
        std::fs::rename(from, to)
    }

    pub fn remove_file(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::remove_file(path)
    }

    pub fn remove_dir_all(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::remove_dir_all(path)
    }

    /// Refuses a folder that is not empty.
    pub fn remove_dir(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::remove_dir(path)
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

/// No longer than Go's, which has up to 10 digits: a name near the file system's limit gets its temporary file in both.
fn random_suffix() -> String {
    crate::random::hex(4)
}
