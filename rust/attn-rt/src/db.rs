#![expect(
    clippy::disallowed_types,
    reason = "db wrapper owns its dedicated database threads and connections"
)]

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;
use std::time::Duration;

use parking_lot::{Mutex, RwLock};
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::{FromSql, ValueRef};
use rusqlite::{Connection, OpenFlags, Row, Transaction, TransactionBehavior};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::task::TaskTracker;
use tokio_util::task::task_tracker::TaskTrackerToken;

use crate::files::{self, Fs};
use crate::golang::text::PathError;
use crate::{BoxFuture, golang, panics};

enum Job {
    OverFiles(Box<dyn FnOnce(rusqlite::Result<&mut Connections>) + Send>),
    /// One turn of a future of `near`, whose reads find the files of the thread themselves.
    Turn(Box<dyn FnOnce() + Send>),
}

struct OpenHere {
    files: Connections,
    of: Arc<RwLock<()>>,
}

thread_local! {
    static OPEN_HERE: RefCell<Option<OpenHere>> = const { RefCell::new(None) };
}

thread_local! {
    /// Set while a worker polls a future of `near`: whether the future asked for a thread that reads the database.
    static ASKED_TO_MOVE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Opens the files of a thread that reads. The thread calls it when it first gets work, and again if that failed.
pub type Opening = Box<dyn FnMut() -> rusqlite::Result<Connections> + Send>;

enum Serves {
    Open(Box<Connections>),
    Opens(Opening),
}

/// The files that one database thread has open. Every thread of a `Database` has the same ones, and one lock covers them,
/// so a closure can write one file and then another without waiting for a second thread.
pub struct Connections {
    pub home: Connection,
    pub mirror: Option<Connection>,
    pub machine: Option<Connection>,
}

impl From<Connection> for Connections {
    fn from(home: Connection) -> Connections {
        Connections {
            home,
            mirror: None,
            machine: None,
        }
    }
}

// Not measured: a caller past it waits for room, so the number bounds memory and never fails a write.
const QUEUED_JOBS: usize = 1024;
/// What a worker of attnd has, because `near` runs any task of the daemon here. The deepest that a debug build used was
/// 2.2 MB. Memory is taken when used.
const STACK: usize = 16 << 20;
/// mattn/go-sqlite3's default, which Go's DSN keeps.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Go's sqliteDSN (internal/store/sqlite.go) and mattn/go-sqlite3's own build, set here because rusqlite's bundled
/// build turns foreign keys on and syncs a WAL fully. `tests/sqlite.rs` holds every setting against what Go reads.
const PRAGMAS: &[(&str, &str)] = &[
    ("journal_mode", "WAL"),
    ("synchronous", "NORMAL"),
    ("foreign_keys", "OFF"),
];

/// Whether a setting belongs to the home, which the triggers that copy settings to outposts ask (Go's setting.ClassOf).
pub type HomeSetting = fn(&str) -> Result<bool, String>;

#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

fn refused(text: String) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(Box::new(Refused(text)))
}

/// Go's sqliteConnector.Connect: the two functions the schema's triggers call. Only a connection that writes copies
/// may change a copied row.
fn register_functions(
    conn: &Connection,
    home_setting: HomeSetting,
    writes_copies: bool,
) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        "attn_require_copy_applier",
        2,
        FunctionFlags::SQLITE_UTF8,
        move |ctx| {
            let (table, key) = (string_argument(ctx, 0)?, string_argument(ctx, 1)?);
            match writes_copies {
                true => Ok(true),
                false => Err(refused(format!("cannot write copied {table} row {key}"))),
            }
        },
    )?;
    conn.create_scalar_function(
        "attn_home_setting",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| home_setting(&string_argument(ctx, 0)?).map_err(refused),
    )
}

/// A column whose text may be stored as bytes, which Go scans like a text. A byte that is not UTF-8 becomes U+FFFD, where a
/// string of Go keeps it until it is sent. rusqlite refuses both.
pub fn scan<T: FromSql>(row: &Row, column: usize) -> rusqlite::Result<T> {
    let value = row.get_ref(column)?;
    let (ValueRef::Text(raw) | ValueRef::Blob(raw)) = value else {
        return row.get(column);
    };
    let as_text = || {
        let text = golang::tolerant_text(raw);
        T::column_result(ValueRef::Text(text.as_bytes()))
    };
    T::column_result(value)
        .or_else(|_| as_text())
        .or_else(|_| row.get(column))
}

/// What go-sqlite3 gives a function that takes a string, short of the bytes that are not UTF-8.
fn string_argument(ctx: &Context<'_>, at: usize) -> rusqlite::Result<String> {
    let (ValueRef::Text(bytes) | ValueRef::Blob(bytes)) = ctx.get_raw(at) else {
        return Err(refused("argument must be BLOB or TEXT".into()));
    };
    Ok(golang::tolerant_text(bytes).into_owned())
}

#[derive(Debug)]
pub enum DbError {
    Closed,
    Sqlite(rusqlite::Error),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Closed => f.write_str("sql: database is closed"),
            DbError::Sqlite(rusqlite::Error::SqlInputError { msg, .. }) => f.write_str(msg),
            DbError::Sqlite(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for DbError {}

impl From<rusqlite::Error> for DbError {
    fn from(err: rusqlite::Error) -> DbError {
        DbError::Sqlite(err)
    }
}

/// The daemon's database. One thread writes. A write holds the lock from before its transaction until what it changed in
/// memory is in place, so a `read` finds either all of a write or nothing of it, in rows and in memory. A `snapshot` takes
/// no lock: it sees the rows of one moment, never waits for a write, and may find memory ahead of or behind its rows.
pub struct Database {
    write: Pool,
    read: Pool,
    snapshot: Pool,
    /// A permit for each thread of `snapshot`, held by the work of `near` that is there.
    room: Arc<Semaphore>,
    lock: Arc<RwLock<()>>,
    threads: TaskTracker,
}

type Queue = Mutex<Option<mpsc::Sender<Job>>>;

type Called = std::sync::mpsc::Receiver<()>;

/// A queue and the threads that serve it. Only the first of them works from the start; each other one rests until there
/// is more work than the threads at work, so a connection is opened only when none is free.
struct Pool {
    queue: Queue,
    threads: usize,
    resting: Mutex<Vec<std::sync::mpsc::Sender<()>>>,
    /// The work that is queued or running.
    load: Arc<AtomicUsize>,
}

/// One piece of a pool's load, until it is dropped.
struct Load(Arc<AtomicUsize>);

impl Drop for Load {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Pool {
    fn new(
        queue: mpsc::Sender<Job>,
        threads: usize,
        resting: Vec<std::sync::mpsc::Sender<()>>,
    ) -> Pool {
        Pool {
            queue: Mutex::new(Some(queue)),
            threads,
            resting: Mutex::new(resting),
            load: Arc::default(),
        }
    }

    fn take_on(&self) -> Load {
        let load = self.load.fetch_add(1, Ordering::SeqCst) + 1;
        let mut resting = self.resting.lock();
        if load > self.threads - resting.len()
            && let Some(call) = resting.pop()
        {
            let _ = call.send(());
        }
        Load(self.load.clone())
    }

    fn close(&self) {
        self.queue.lock().take();
        self.resting.lock().clear();
    }
}

/// A connection for the caller's own thread, such as one that creates a database before the daemon opens it.
pub fn connect(fs: &Fs, path: &Path, home_setting: HomeSetting) -> rusqlite::Result<Connection> {
    open_connection(fs, path, home_setting, false)
}

/// A connection of a thread that only reads.
pub fn connect_reader(
    fs: &Fs,
    path: &Path,
    home_setting: HomeSetting,
) -> rusqlite::Result<Connection> {
    let conn = connect(fs, path, home_setting)?;
    conn.pragma_update(None, "query_only", "ON")?;
    Ok(conn)
}

/// A connection whose writes may change rows that are copies of another machine's, as Go's transactWritingCopies lets
/// the migrations do.
pub fn connect_writing_copies(
    fs: &Fs,
    path: &Path,
    home_setting: HomeSetting,
) -> rusqlite::Result<Connection> {
    open_connection(fs, path, home_setting, true)
}

/// Lets the writes of `section` change rows that are copies of another machine's, on a connection that otherwise refuses
/// them.
pub fn writing_copies<T, E: From<rusqlite::Error>>(
    conn: &Connection,
    home_setting: HomeSetting,
    section: impl FnOnce(&Connection) -> Result<T, E>,
) -> Result<T, E> {
    register_functions(conn, home_setting, true)?;
    let done = section(conn);
    register_functions(conn, home_setting, false)?;
    done
}

/// For a database that may belong to another build: it is read and never changed, as Go's CheckSchema reads one.
pub fn connect_read_only(fs: &Fs, path: &Path) -> rusqlite::Result<Connection> {
    #[expect(
        clippy::disallowed_methods,
        reason = "db wrapper owns its dedicated database threads and connections"
    )]
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|err| naming_the_cause(fs, path, err))?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// go-sqlite3 ends the words of a file that SQLite cannot open with the system's error, where rusqlite puts the path.
fn naming_the_cause(fs: &Fs, path: &Path, err: rusqlite::Error) -> rusqlite::Error {
    let rusqlite::Error::SqliteFailure(failure, Some(said)) = err else {
        return err;
    };
    let words = said.strip_suffix(&format!(": {}", path.display()));
    let cause = fs.open(std::fs::OpenOptions::new().read(true), path).err();
    let named = words.zip(cause).map(|(words, cause)| {
        let cause = golang::text::os_error(&cause);
        format!("{words}: {cause}")
    });
    rusqlite::Error::SqliteFailure(failure, Some(named.unwrap_or(said)))
}

/// For a database that no one has open and that may be of any build: nothing about it is set or changed.
pub fn connect_as_it_is(_: &Fs, path: &Path) -> rusqlite::Result<Connection> {
    #[expect(
        clippy::disallowed_methods,
        reason = "db wrapper owns its dedicated database threads and connections"
    )]
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Go's ensurePrivateSQLiteFile: the database and the journals that SQLite gives its mode are the user's alone. A
/// database that is there is never opened here, because closing it drops every lock this process holds on it.
fn make_private(fs: &Fs, path: &Path) -> Result<(), PathError> {
    use std::os::unix::fs::PermissionsExt;
    create_private(fs, path)?;
    for suffix in ["", "-wal", "-shm"] {
        let file = PathBuf::from(format!("{}{suffix}", path.display()));
        match fs.set_permissions(&file, std::fs::Permissions::from_mode(0o600)) {
            Err(err) if !(!suffix.is_empty() && err.kind() == std::io::ErrorKind::NotFound) => {
                return Err(PathError::new("chmod", &file.to_string_lossy(), err));
            }
            _ => {}
        }
    }
    Ok(())
}

fn create_private(fs: &Fs, path: &Path) -> Result<(), PathError> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut how = std::fs::OpenOptions::new();
    how.write(true).create_new(true).mode(0o600);
    match fs.open(&how, path) {
        Err(err) if err.kind() != std::io::ErrorKind::AlreadyExists => {
            Err(PathError::new("open", &path.to_string_lossy(), err))
        }
        _ => Ok(()),
    }
}

fn open_connection(
    fs: &Fs,
    path: &Path,
    home_setting: HomeSetting,
    writes_copies: bool,
) -> rusqlite::Result<Connection> {
    if path != Path::new(":memory:") {
        make_private(fs, path).map_err(|err| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
                Some(err.to_string()),
            )
        })?;
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "db wrapper owns its dedicated database threads and connections"
    )]
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    for (pragma, value) in PRAGMAS {
        conn.pragma_update(None, pragma, value)?;
    }
    register_functions(&conn, home_setting, writes_copies)?;
    Ok(conn)
}

fn serve(
    name: String,
    files: Serves,
    of: Arc<RwLock<()>>,
    jobs: Arc<Mutex<mpsc::Receiver<Job>>>,
    serving: TaskTrackerToken,
    called: Option<Called>,
) -> std::io::Result<()> {
    let serve = move || {
        let open_here = |files| {
            let of = of.clone();
            OPEN_HERE.set(Some(OpenHere { files, of }));
        };
        let mut opening = match files {
            Serves::Open(files) => {
                open_here(*files);
                None
            }
            Serves::Opens(opening) => Some(opening),
        };
        if let Some(called) = called
            && called.recv().is_err()
        {
            return;
        }
        loop {
            let job = jobs.lock().blocking_recv();
            let Some(job) = job else { break };
            let failed = match opening.as_mut().map(|open| open()) {
                Some(Ok(files)) => {
                    open_here(files);
                    opening = None;
                    None
                }
                Some(Err(err)) => Some(err),
                None => None,
            };
            match (job, failed) {
                (Job::Turn(turn), _) => turn(),
                (Job::OverFiles(job), Some(err)) => job(Err(err)),
                (Job::OverFiles(job), None) => OPEN_HERE.with_borrow_mut(|open| {
                    if let Some(open) = open {
                        job(Ok(&mut open.files));
                    }
                }),
            }
        }
        drop(OPEN_HERE.take());
        drop(serving);
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "db wrapper owns its dedicated database threads and connections"
    )]
    std::thread::Builder::new()
        .name(name)
        .stack_size(STACK)
        .spawn(serve)
        .map(|_| ())
}

impl Database {
    /// `readers` threads serve `read`, and as many `snapshot`. A database in memory is one connection, whose thread
    /// serves everything, as it does for a database without readers.
    pub fn open(
        fs: &Fs,
        path: &Path,
        readers: usize,
        home_setting: HomeSetting,
    ) -> Result<Database, String> {
        let failed = |err: &dyn std::fmt::Display| format!("open {}: {err}", path.display());
        let writer = connect(fs, path, home_setting).map_err(|err| failed(&err))?;
        let reading = || -> Vec<Opening> {
            if path == Path::new(":memory:") {
                return Vec::new();
            }
            (0..readers)
                .map(|_| {
                    let path = path.to_path_buf();
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "db wrapper owns its dedicated database threads and connections"
                    )]
                    let open = move || {
                        files::here(|fs| connect_reader(fs, &path, home_setting))
                            .map(Connections::from)
                    };
                    Box::new(open) as Opening
                })
                .collect()
        };
        Database::over(writer.into(), reading(), reading()).map_err(|err| failed(&err))
    }

    /// Writes on a connection that is open already. Without `readers` or without `snapshots`, the writer's thread serves
    /// those too.
    pub fn over(
        writer: Connections,
        readers: Vec<Opening>,
        snapshots: Vec<Opening>,
    ) -> std::io::Result<Database> {
        let threads = TaskTracker::new();
        let lock = Arc::<RwLock<()>>::default();
        let (write, writes) = mpsc::channel(QUEUED_JOBS);
        serve(
            "db-writer".into(),
            Serves::Open(Box::new(writer)),
            lock.clone(),
            Arc::new(Mutex::new(writes)),
            threads.token(),
            None,
        )?;
        let reading = |name: &str, serving: Vec<Opening>| {
            if serving.is_empty() {
                return Ok(Pool::new(write.clone(), 1, Vec::new()));
            }
            let (read, reads) = mpsc::channel(QUEUED_JOBS);
            let reads = Arc::new(Mutex::new(reads));
            let count = serving.len();
            let mut resting = Vec::new();
            for (n, files) in serving.into_iter().enumerate() {
                let called = (n > 0).then(|| {
                    let (call, called) = std::sync::mpsc::channel();
                    resting.push(call);
                    called
                });
                serve(
                    format!("db-{name}-{n}"),
                    Serves::Opens(files),
                    lock.clone(),
                    reads.clone(),
                    threads.token(),
                    called,
                )?;
            }
            Ok::<_, std::io::Error>(Pool::new(read, count, resting))
        };
        let room = Arc::new(Semaphore::new(snapshots.len().max(1)));
        Ok(Database {
            room,
            read: reading("reader", readers)?,
            snapshot: reading("snapshot", snapshots)?,
            write: Pool::new(write, 1, Vec::new()),
            lock,
            threads,
        })
    }

    async fn submit<T: Send + 'static, E: From<DbError> + Send + 'static>(
        pool: &Pool,
        job: impl FnOnce(&mut Connections) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let queue = pool.queue.lock().clone().ok_or(DbError::Closed)?;
        let (answer, answered) = oneshot::channel();
        let running = panics::running_job();
        let load = pool.take_on();
        let job = Job::OverFiles(Box::new(move |files| {
            let done = match files {
                Ok(files) => panics::carrying(running, || job(files)),
                Err(err) => Err(DbError::from(err).into()),
            };
            drop(load);
            let _ = answer.send(done);
        }));
        queue.send(job).await.map_err(|_| DbError::Closed)?;
        drop(queue);
        answered.await.map_err(|_| DbError::Closed)?
    }

    /// A read in `near` runs where the work is, once that is a thread of the database. Any other goes to a thread of the queue.
    async fn ask<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        pool: &Pool,
        job: impl FnOnce(&mut Connections) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        std::future::poll_fn(|cx| match ASKED_TO_MOVE.get() {
            Some(false) => {
                ASKED_TO_MOVE.set(Some(true));
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            _ => Poll::Ready(()),
        })
        .await;
        let open = pool.queue.lock().is_some();
        let here = OPEN_HERE.with_borrow_mut(|here| match here {
            Some(here) if open && Arc::ptr_eq(&here.of, &self.lock) => Ok(job(&mut here.files)),
            _ => Err(job),
        });
        match here {
            Ok(done) => done,
            Err(job) => Database::submit(pool, job).await,
        }
    }

    /// Runs work that asks the database many things. It moves to a thread for snapshots when it first asks, and stays there
    /// until it waits for something else, so its reads are calls and not visits to another thread each. While every such
    /// thread has work of this kind, each read goes to a queue as any other does, so slow work never stops the reads.
    pub async fn near<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> T {
        let mut work: BoxFuture<T> = Box::pin(work);
        loop {
            let on_worker = std::future::poll_fn(|cx| {
                let has_room = self.room.available_permits() > 0;
                let outer = ASKED_TO_MOVE.replace(has_room.then_some(false));
                let polled = work.as_mut().poll(cx);
                match (polled, ASKED_TO_MOVE.replace(outer)) {
                    (Poll::Ready(done), _) => Poll::Ready(Some(done)),
                    (Poll::Pending, Some(true)) => Poll::Ready(None),
                    (Poll::Pending, _) => Poll::Pending,
                }
            });
            if let Some(done) = on_worker.await {
                return done;
            }
            let Ok(room) = self.room.clone().try_acquire_owned() else {
                continue;
            };
            let queue = self.snapshot.queue.lock().clone();
            let Some(queue) = queue else {
                return work.await;
            };
            let load = self.snapshot.take_on();
            work = match Database::turn(queue, room, load, work).await {
                Ok(done) => return done,
                Err(waiting) => waiting,
            };
        }
    }

    /// Polls the work once on a thread of the queue. Work that then waits comes back.
    async fn turn<T: Send + 'static>(
        queue: mpsc::Sender<Job>,
        room: OwnedSemaphorePermit,
        load: Load,
        mut work: BoxFuture<T>,
    ) -> Result<T, BoxFuture<T>> {
        let waker = std::future::poll_fn(|cx| Poll::Ready(cx.waker().clone())).await;
        let runtime = tokio::runtime::Handle::current();
        let running = panics::running_job();
        let (hand_back, handed_back) = oneshot::channel();
        let turn = Job::Turn(Box::new(move || {
            let _runtime = runtime.enter();
            let mut cx = std::task::Context::from_waker(&waker);
            let polled = panics::carrying(running, || work.as_mut().poll(&mut cx));
            drop((room, load));
            let _ = hand_back.send(match polled {
                Poll::Ready(done) => Ok(done),
                Poll::Pending => Err(work),
            });
        }));
        let _ = queue.send(turn).await;
        drop(queue);
        match handed_back.await {
            Ok(polled) => polled,
            Err(_) => std::future::pending().await,
        }
    }

    /// Runs the closure in one immediate transaction on the writer thread: Ok commits, Err rolls back. Once the job is
    /// queued it runs whether or not the caller still waits.
    pub async fn write<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        self.write_then(job, |_, _| {}).await
    }

    /// As `write`, then runs `committed` before the lock goes, so what it changes in memory is in commit order and happens
    /// even when the caller has gone. It must not block on anything but memory, and must not call the database.
    pub async fn write_then<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
        committed: impl FnOnce(&Connection, &T) + Send + 'static,
    ) -> Result<T, E> {
        self.with_writer(move |conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(DbError::from)?;
            let value = job(&tx)?;
            tx.commit().map_err(DbError::from)?;
            committed(conn, &value);
            Ok(value)
        })
        .await
    }

    /// Hands the closure the writer's connection with the lock held, for a section that is more than one transaction.
    pub async fn with_writer<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        section: impl FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        self.write_files(move |files| section(&mut files.home))
            .await
    }

    /// `with_writer` over every file of the thread.
    pub async fn write_files<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        section: impl FnOnce(&mut Connections) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let lock = self.lock.clone();
        Database::submit(&self.write, move |files| {
            let _writing = lock.write();
            section(files)
        })
        .await
    }

    /// `write_files` without the lock. It still waits its turn behind the writes before it.
    pub async fn write_files_unlocked<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        section: impl FnOnce(&mut Connections) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        Database::submit(&self.write, section).await
    }

    /// Runs the closure in one transaction under the read lock.
    pub async fn read<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        self.read_files(move |files| {
            let tx = files.home.transaction().map_err(DbError::from)?;
            job(&tx)
        })
        .await
    }

    /// Runs the closure under the read lock over every file of the thread, in no transaction.
    pub async fn read_files<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&mut Connections) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let lock = self.lock.clone();
        self.ask(&self.read, move |files| {
            let _reading = lock.read();
            job(files)
        })
        .await
    }

    /// Runs the closure in one transaction without the lock.
    pub async fn snapshot<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        self.snapshot_files(move |files| {
            let tx = files.home.transaction().map_err(DbError::from)?;
            job(&tx)
        })
        .await
    }

    /// Runs the closure without the lock over every file of the thread, in no transaction.
    pub async fn snapshot_files<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&mut Connections) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        self.ask(&self.snapshot, job).await
    }

    /// For long work over a connection of its own, such as a copy of the whole file: it runs on a file thread. `close`
    /// waits for it.
    pub async fn alone<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        work: impl FnOnce(&Fs) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let running = {
            let open = self.write.queue.lock();
            open.as_ref().map(|_| self.threads.token())
        };
        let running = running.ok_or(DbError::Closed)?;
        files::run(move |fs| {
            let _running = running;
            work(fs)
        })
        .await
    }

    /// Refuses new jobs, then waits until the queued ones have run and every connection is closed. Each caller waits.
    pub async fn close(&self) {
        for pool in [&self.write, &self.read, &self.snapshot] {
            pool.close();
        }
        self.threads.close();
        self.threads.wait().await;
    }
}
