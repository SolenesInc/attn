#![allow(clippy::disallowed_types)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Mutex, RwLock};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use tokio::sync::{mpsc, oneshot};
use tokio_util::task::TaskTracker;
use tokio_util::task::task_tracker::TaskTrackerToken;

use crate::files::Fs;

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

// Not measured: a caller past it waits for room, so the number bounds memory and never fails a write.
const QUEUED_JOBS: usize = 1024;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum DbError {
    Closed,
    Sqlite(rusqlite::Error),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Closed => f.write_str("sql: database is closed"),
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
#[allow(clippy::disallowed_methods)]
pub fn connect(_: &Fs, path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    Ok(conn)
}

#[allow(clippy::disallowed_methods)]
fn serve(
    name: String,
    mut conn: Connection,
    jobs: Arc<Mutex<mpsc::Receiver<Job>>>,
    serving: TaskTrackerToken,
) -> std::io::Result<()> {
    let serve = move || {
        loop {
            let job = jobs.lock().blocking_recv();
            match job {
                Some(job) => job(&mut conn),
                None => break,
            }
        }
        drop(conn);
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
    pub fn open(fs: &Fs, path: &Path, readers: usize) -> Result<Database, String> {
        let failed = |err: &dyn std::fmt::Display| format!("open {}: {err}", path.display());
        let threads = TaskTracker::new();
        let (write, writes) = mpsc::channel(QUEUED_JOBS);
        let writer = connect(fs, path).map_err(|err| failed(&err))?;
        writer
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|err| failed(&err))?;
        serve(
            "db-writer".into(),
            writer,
            Arc::new(Mutex::new(writes)),
            threads.token(),
        )
        .map_err(|err| failed(&err))?;
        let reading = |name: &str| {
            if readers == 0 || path == Path::new(":memory:") {
                return Ok(write.clone());
            }
            let (read, reads) = mpsc::channel(QUEUED_JOBS);
            let reads = Arc::new(Mutex::new(reads));
            for n in 0..readers {
                let conn = connect(fs, path).map_err(|err| failed(&err))?;
                conn.pragma_update(None, "query_only", "ON")
                    .map_err(|err| failed(&err))?;
                let name = format!("db-{name}-{n}");
                serve(name, conn, reads.clone(), threads.token()).map_err(|err| failed(&err))?;
            }
            Ok::<_, String>(read)
        };
        Ok(Database {
            read: Mutex::new(Some(reading("reader")?)),
            snapshot: Mutex::new(Some(reading("snapshot")?)),
            write: Mutex::new(Some(write)),
            lock: Arc::default(),
            threads,
        })
    }

    async fn submit<T: Send + 'static, E: From<DbError> + Send + 'static>(
        queue: &Queue,
        job: impl FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let queue = queue.lock().clone().ok_or(DbError::Closed)?;
        let (answer, answered) = oneshot::channel();
        let boxed: Job = Box::new(move |conn| {
            let _ = answer.send(job(conn));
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
        let lock = self.lock.clone();
        Database::submit(&self.write, move |conn| {
            let _writing = lock.write();
            section(conn)
        })
        .await
    }

    /// Runs the closure in one transaction under the read lock.
    pub async fn read<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let lock = self.lock.clone();
        Database::submit(&self.read, move |conn| {
            let _reading = lock.read();
            let tx = conn.transaction().map_err(DbError::from)?;
            job(&tx)
        })
        .await
    }

    /// Runs the closure in one transaction without the lock.
    pub async fn snapshot<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        Database::submit(&self.snapshot, move |conn| {
            let tx = conn.transaction().map_err(DbError::from)?;
            job(&tx)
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
