#![allow(clippy::disallowed_types)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Mutex, RwLock};
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::{FromSql, ValueRef};
use rusqlite::{Connection, OpenFlags, Row, Transaction, TransactionBehavior};
use tokio::sync::{mpsc, oneshot};
use tokio_util::task::TaskTracker;
use tokio_util::task::task_tracker::TaskTrackerToken;

use crate::files::{self, Fs};
use crate::golang::text::PathError;
use crate::{golang, panics};

type Job = Box<dyn FnOnce(&mut Connections) + Send>;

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
    write: Queue,
    read: Queue,
    snapshot: Queue,
    lock: Arc<RwLock<()>>,
    threads: TaskTracker,
}

type Queue = Mutex<Option<mpsc::Sender<Job>>>;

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
#[allow(clippy::disallowed_methods)]
pub fn connect_read_only(fs: &Fs, path: &Path) -> rusqlite::Result<Connection> {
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
#[allow(clippy::disallowed_methods)]
pub fn connect_as_it_is(_: &Fs, path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Go's ensurePrivateSQLiteFile: the database and the journals that SQLite gives its mode are the user's alone.
fn make_private(fs: &Fs, path: &Path) -> Result<(), PathError> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    fs.open(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600),
        path,
    )
    .map_err(|err| PathError::new("open", &path.to_string_lossy(), err))?;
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

#[allow(clippy::disallowed_methods)]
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
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    for (pragma, value) in PRAGMAS {
        conn.pragma_update(None, pragma, value)?;
    }
    register_functions(&conn, home_setting, writes_copies)?;
    Ok(conn)
}

#[allow(clippy::disallowed_methods)]
fn serve(
    name: String,
    mut files: Connections,
    jobs: Arc<Mutex<mpsc::Receiver<Job>>>,
    serving: TaskTrackerToken,
) -> std::io::Result<()> {
    let serve = move || {
        loop {
            let job = jobs.lock().blocking_recv();
            match job {
                Some(job) => job(&mut files),
                None => break,
            }
        }
        drop(files);
        drop(serving);
    };
    std::thread::Builder::new()
        .name(name)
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
        let reading = || -> rusqlite::Result<Vec<Connections>> {
            if path == Path::new(":memory:") {
                return Ok(Vec::new());
            }
            (0..readers)
                .map(|_| connect_reader(fs, path, home_setting).map(Connections::from))
                .collect()
        };
        let (readers, snapshots) = (
            reading().map_err(|err| failed(&err))?,
            reading().map_err(|err| failed(&err))?,
        );
        Database::over(writer.into(), readers, snapshots).map_err(|err| failed(&err))
    }

    /// Serves connections that are open already. Without `readers` or without `snapshots`, the writer's thread serves
    /// those too.
    pub fn over(
        writer: Connections,
        readers: Vec<Connections>,
        snapshots: Vec<Connections>,
    ) -> std::io::Result<Database> {
        let threads = TaskTracker::new();
        let (write, writes) = mpsc::channel(QUEUED_JOBS);
        serve(
            "db-writer".into(),
            writer,
            Arc::new(Mutex::new(writes)),
            threads.token(),
        )?;
        let reading = |name: &str, serving: Vec<Connections>| {
            if serving.is_empty() {
                return Ok(write.clone());
            }
            let (read, reads) = mpsc::channel(QUEUED_JOBS);
            let reads = Arc::new(Mutex::new(reads));
            for (n, files) in serving.into_iter().enumerate() {
                serve(
                    format!("db-{name}-{n}"),
                    files,
                    reads.clone(),
                    threads.token(),
                )?;
            }
            Ok::<_, std::io::Error>(read)
        };
        Ok(Database {
            read: Mutex::new(Some(reading("reader", readers)?)),
            snapshot: Mutex::new(Some(reading("snapshot", snapshots)?)),
            write: Mutex::new(Some(write)),
            lock: Arc::default(),
            threads,
        })
    }

    async fn submit<T: Send + 'static, E: From<DbError> + Send + 'static>(
        queue: &Queue,
        job: impl FnOnce(&mut Connections) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let queue = queue.lock().clone().ok_or(DbError::Closed)?;
        let (answer, answered) = oneshot::channel();
        let running = panics::running_job();
        let boxed: Job = Box::new(move |files| {
            let _ = answer.send(panics::carrying(running, || job(files)));
        });
        queue.send(boxed).await.map_err(|_| DbError::Closed)?;
        drop(queue);
        answered.await.map_err(|_| DbError::Closed)?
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
        Database::submit(&self.read, move |files| {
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
        Database::submit(&self.snapshot, job).await
    }

    /// For long work over a connection of its own, such as a copy of the whole file: it runs on a file thread. `close`
    /// waits for it.
    pub async fn alone<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        work: impl FnOnce(&Fs) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let running = {
            let open = self.write.lock();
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
        for queue in [&self.write, &self.read, &self.snapshot] {
            queue.lock().take();
        }
        self.threads.close();
        self.threads.wait().await;
    }
}
