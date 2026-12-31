use std::collections::{BTreeMap, VecDeque};
use std::fs::{DirEntry, File, Metadata, OpenOptions, Permissions};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::IntoRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use tokio::sync::{Semaphore, SemaphorePermit, oneshot};

/// Every file call goes through it. It is handed out only on a thread that may block, so a worker of the runtime cannot
/// make one.
pub struct Fs(());

/// [Fs] on a thread that nothing else needs. What searches the folders of the user's PATH asks for it, because one of them
/// can lie on a disk that never answers.
pub struct Outside(Fs);

impl std::ops::Deref for Outside {
    type Target = Fs;

    fn deref(&self) -> &Fs {
        &self.0
    }
}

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
pub fn start<T: Send + 'static>(
    work: impl FnOnce(&Fs) -> T + Send + 'static,
) -> impl Future<Output = T> + Send {
    let started = match tokio::runtime::Handle::try_current() {
        Ok(runtime) => {
            let running = crate::panics::running_job();
            #[expect(
                clippy::disallowed_methods,
                reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
            )]
            let handle =
                runtime.spawn_blocking(move || crate::panics::carrying(running, || work(&Fs(()))));
            Ok(handle)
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

type Work = Box<dyn FnOnce() + Send>;

/// What `clean_up_outside` was given while every thread was taken.
static LEFT: Mutex<VecDeque<Work>> = Mutex::new(VecDeque::new());

/// One of the threads that `outside` has. Whoever gives one back passes it on to what is left to clean up.
struct Thread(Option<SemaphorePermit<'static>>);

impl Thread {
    async fn free() -> Thread {
        Thread(FREE.acquire().await.ok())
    }

    fn run(self, work: impl FnOnce() + Send + 'static) {
        on_own_thread(move || {
            let _taken = self;
            work();
        });
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        drop(self.0.take());
        clean_up_what_is_left();
    }
}

fn clean_up_what_is_left() {
    if LEFT.lock().is_empty() {
        return;
    }
    if let Ok(free) = FREE.try_acquire() {
        Thread(Some(free)).run(|| {
            let next = LEFT.lock().pop_front();
            if let Some(work) = next {
                work();
            }
        });
    }
}

/// For a path that a client names. It can lead to a disk that never answers, so the work gets a thread that nothing else
/// needs, and that no stop waits for. Like `run`, what has started goes on when the caller leaves.
pub async fn outside<T: Send + 'static>(work: impl FnOnce(&Outside) -> T + Send + 'static) -> T {
    let running = crate::panics::running_job();
    let thread = Thread::free().await;
    let (hand_over, done) = oneshot::channel();
    thread.run(move || {
        let _ = hand_over.send(crate::panics::carrying(running, || work(&Outside(Fs(())))));
    });
    match done.await {
        Ok(done) => done,
        Err(_) => std::future::pending().await,
    }
}

struct Glances {
    waiting: BTreeMap<u64, Work>,
    asked: u64,
    /// The thread that takes what waits. One that was replaced takes no more.
    looker: Option<u64>,
    lookers: u64,
}

static GLANCES: Mutex<Glances> = Mutex::new(Glances {
    waiting: BTreeMap::new(),
    asked: 0,
    looker: None,
    lookers: 0,
});

/// A look that was asked for. It is taken back when nobody waits for it any more.
struct Asked(u64);

impl Asked {
    fn waits(&self) -> bool {
        GLANCES.lock().waiting.contains_key(&self.0)
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        let unseen = GLANCES.lock().waiting.remove(&self.0);
        drop(unseen);
    }
}

/// Starting a thread and fifty stats on it take 0.11 ms, and 1.05 ms at most in 2,000 tries (Linux, 2026-12-24).
const GLANCE_WAIT: Duration = Duration::from_millis(20);

/// `outside` for a look that takes no time, such as the stat of a file that is polled. Looks share one thread, and when it
/// stands before a disk that does not answer another takes its place.
pub async fn glance<T: Send + 'static>(look: impl FnOnce(&Fs) -> T + Send + 'static) -> T {
    let running = crate::panics::running_job();
    let (hand_over, mut done) = oneshot::channel();
    let look: Work = Box::new(move || {
        let _ = hand_over.send(crate::panics::carrying(running, || look(&Fs(()))));
    });
    let (asked, mut looker) = {
        let mut glances = GLANCES.lock();
        glances.asked += 1;
        let asked = glances.asked;
        glances.waiting.insert(asked, look);
        (Asked(asked), glances.looker)
    };
    if looker.is_none() {
        looker = replace_looker(looker).await;
    }
    let seen = loop {
        match crate::realtime::io_timeout(GLANCE_WAIT, &mut done).await {
            Ok(seen) => break seen,
            Err(_) if asked.waits() => looker = replace_looker(looker).await,
            Err(_) => break done.await,
        }
    };
    match seen {
        Ok(seen) => seen,
        Err(_) => std::future::pending().await,
    }
}

/// Starts a thread in the place of the one that a caller waited for, unless another caller has, and answers which one looks
/// now.
async fn replace_looker(replaced: Option<u64>) -> Option<u64> {
    let thread = Thread::free().await;
    let mut glances = GLANCES.lock();
    if glances.looker == replaced && !glances.waiting.is_empty() {
        glances.lookers += 1;
        let this = glances.lookers;
        glances.looker = Some(this);
        thread.run(move || look_at_waiting(this));
    }
    glances.looker
}

fn look_at_waiting(this: u64) {
    loop {
        let next = {
            let mut glances = GLANCES.lock();
            if glances.looker != Some(this) {
                return;
            }
            let next = glances.waiting.pop_first();
            if next.is_none() {
                glances.looker = None;
            }
            next
        };
        match next {
            Some((_, look)) => look(),
            None => return,
        }
    }
}

/// For what `outside` opened and nobody uses any more: closing it can hang as well. The caller does not wait.
pub fn drop_outside(opened: impl Send + 'static) {
    clean_up_outside(move |_| drop(opened));
}

/// `outside` for what a `Drop` cleans up, also on a thread outside the runtime: the caller does not wait, and the work
/// starts at once unless every thread is taken.
pub fn clean_up_outside(work: impl FnOnce(&Fs) + Send + 'static) {
    LEFT.lock().push_back(Box::new(move || work(&Fs(()))));
    clean_up_what_is_left();
}

/// Go's File.Close, for a disk that tells only then that it could not keep what was written. Dropping a file hides that.
pub fn close(file: File) -> Result<()> {
    match unsafe { libc::close(file.into_raw_fd()) } {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

/// Writes the whole content and closes the file. A failure names the call that failed.
pub fn write_and_close(
    mut file: File,
    content: &[u8],
) -> std::result::Result<(), (&'static str, Error)> {
    use std::io::Write;
    let written = file.write_all(content).map_err(|err| ("write", err));
    let closed = close(file).map_err(|err| ("close", err));
    written.and(closed)
}

/// Threads that have done their work and wait for the next. There are never fewer of them than works in `handed`, so
/// none waits behind one that stands before a disk that does not answer.
struct Resting {
    handed: VecDeque<Work>,
    threads: usize,
}

static RESTING: Mutex<Resting> = Mutex::new(Resting {
    handed: VecDeque::new(),
    threads: 0,
});

static HANDED: Condvar = Condvar::new();

/// Starting a thread cost 0.37 ms of CPU, and a `seed show` started five (Linux, 12 threads, 2026-12-25).
const REST: Duration = Duration::from_secs(10);

fn on_own_thread(work: impl FnOnce() + Send + 'static) {
    let mut work: Work = Box::new(work);
    {
        let mut resting = RESTING.lock();
        if resting.threads > resting.handed.len() {
            resting.handed.push_back(work);
            HANDED.notify_one();
            return;
        }
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
    )]
    std::thread::Builder::new()
        .name("outside files".into())
        .spawn(move || {
            loop {
                work();
                match rest() {
                    Some(next) => work = next,
                    None => return,
                }
            }
        })
        .unwrap_or_else(|err| panic!("start a thread for files: {err}"));
}

fn rest() -> Option<Work> {
    let mut resting = RESTING.lock();
    resting.threads += 1;
    while resting.handed.is_empty() {
        if HANDED.wait_for(&mut resting, REST).timed_out() {
            break;
        }
    }
    resting.threads -= 1;
    resting.handed.pop_front()
}

/// For a thread that may block: the one that starts the process, a database's, or one of the caller's own.
pub fn here<T>(work: impl FnOnce(&Outside) -> T) -> T {
    work(&Outside(Fs(())))
}

impl Fs {
    pub fn open(&self, how: &OpenOptions, path: impl AsRef<Path>) -> Result<File> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        how.open(path)
    }

    pub fn read(&self, path: impl AsRef<Path>) -> Result<Vec<u8>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::read(path)
    }

    pub fn read_to_string(&self, path: impl AsRef<Path>) -> Result<String> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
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
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(path)?;
        let written = file.write_all(content.as_ref());
        let closed = close(file);
        written.and(closed)
    }

    pub fn metadata(&self, path: impl AsRef<Path>) -> Result<Metadata> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::metadata(path)
    }

    pub fn symlink_metadata(&self, path: impl AsRef<Path>) -> Result<Metadata> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::symlink_metadata(path)
    }

    pub fn read_link(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::read_link(path)
    }

    /// Go's os.CreateTemp: a new file that only its owner reads, named by the prefix and what follows it at random.
    pub fn create_temp(&self, dir: impl AsRef<Path>, prefix: &str) -> Result<(File, PathBuf)> {
        loop {
            let path = dir.as_ref().join(prefix.to_string() + &random_suffix());
            let mut how = OpenOptions::new();
            how.read(true).write(true).create_new(true).mode(0o600);
            #[expect(
                clippy::disallowed_methods,
                reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
            )]
            let opened = how.open(&path);
            match opened {
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                made => return Ok((made?, path)),
            }
        }
    }

    pub fn hard_link(&self, held: impl AsRef<Path>, link: impl AsRef<Path>) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::hard_link(held, link)
    }

    pub fn symlink(&self, target: impl AsRef<Path>, link: impl AsRef<Path>) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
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
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        let mut entries = std::fs::read_dir(dir)?.collect::<Result<Vec<_>>>()?;
        entries.sort_by_key(DirEntry::file_name);
        Ok(entries)
    }

    pub fn canonicalize(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::canonicalize(path)
    }

    pub fn set_permissions(&self, path: impl AsRef<Path>, permissions: Permissions) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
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
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::rename(from, to)
    }

    /// As the system's rename, which puts a folder in the place of an empty one.
    pub fn replace_empty_dir(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::rename(from, to)
    }

    pub fn remove_file(&self, path: impl AsRef<Path>) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::remove_file(path)
    }

    pub fn remove_dir_all(&self, path: impl AsRef<Path>) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::remove_dir_all(path)
    }

    /// Refuses a folder that is not empty.
    pub fn remove_dir(&self, path: impl AsRef<Path>) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::remove_dir(path)
    }

    pub fn create_dir(&self, path: impl AsRef<Path>, mode: u32) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::DirBuilder::new().mode(mode).create(path)
    }

    pub fn create_dir_all(&self, path: impl AsRef<Path>, mode: u32) -> Result<()> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(mode)
            .create(path)
    }

    pub fn list(&self, dir: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "files wrapper owns its dedicated filesystem threads and std::fs calls"
        )]
        let entries = std::fs::read_dir(dir)?;
        Ok(entries.flatten().map(|entry| entry.path()).collect())
    }
}

/// No longer than Go's, which has up to 10 digits: a name near the file system's limit gets its temporary file in both.
fn random_suffix() -> String {
    crate::random::hex(4)
}
