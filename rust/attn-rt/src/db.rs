use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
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

pub struct Database {
    write: Mutex<Option<mpsc::Sender<Job>>>,
    read: Mutex<Option<mpsc::Sender<Job>>>,
    threads: TaskTracker,
}

/// A connection for the caller's own thread, such as one that creates a database before the daemon opens it.
#[allow(clippy::disallowed_methods)]
pub fn connect(_: &Fs, path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(conn)
}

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
    /// With no readers the writer thread serves the reads too. A database in memory always works that way, because each
    /// connection to `:memory:` is a database of its own.
    pub fn open(fs: &Fs, path: &Path, readers: usize) -> Result<Database, String> {
        let failed = |err: &dyn std::fmt::Display| format!("open {}: {err}", path.display());
        let readers = if path == Path::new(":memory:") {
            0
        } else {
            readers
        };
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
        if readers == 0 {
            return Ok(Database {
                read: Mutex::new(Some(write.clone())),
                write: Mutex::new(Some(write)),
                threads,
            });
        }
        let (read, reads) = mpsc::channel(QUEUED_JOBS);
        let reads = Arc::new(Mutex::new(reads));
        for n in 0..readers {
            let conn = connect(fs, path).map_err(|err| failed(&err))?;
            conn.pragma_update(None, "query_only", "ON")
                .map_err(|err| failed(&err))?;
            serve(
                format!("db-reader-{n}"),
                conn,
                reads.clone(),
                threads.token(),
            )
            .map_err(|err| failed(&err))?;
        }
        Ok(Database {
            write: Mutex::new(Some(write)),
            read: Mutex::new(Some(read)),
            threads,
        })
    }

    async fn submit<T: Send + 'static, E: From<DbError> + Send + 'static>(
        queue: Option<mpsc::Sender<Job>>,
        job: impl FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let queue = queue.ok_or(DbError::Closed)?;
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

    /// As `write`, then runs `committed` on the writer thread before any later write starts, so what it publishes is
    /// in commit order and happens even when the caller has gone. It must not block on anything but memory. A reader can
    /// see the commit before `committed` has run, so nothing may depend on both the rows and what it publishes.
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

    /// Hands the closure the writer's connection, for a section that holds a lock from before its transaction begins until
    /// after what it changed in memory.
    pub async fn with_writer<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        section: impl FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let queue = self.write.lock().clone();
        Database::submit(queue, section).await
    }

    pub async fn read<T: Send + 'static, E: From<DbError> + Send + 'static>(
        &self,
        job: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        let queue = self.read.lock().clone();
        Database::submit(queue, move |conn| {
            let tx = conn.transaction().map_err(DbError::from)?;
            job(&tx)
        })
        .await
    }

    /// Refuses new jobs, then waits until the queued ones have run and every connection is closed. Each caller waits.
    pub async fn close(&self) {
        self.write.lock().take();
        self.read.lock().take();
        self.threads.close();
        self.threads.wait().await;
    }
}
