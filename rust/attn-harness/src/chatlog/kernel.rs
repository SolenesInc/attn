//! attnx's kernel over attn's own SQLite, and the one thread that has its sessions.

use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, SystemTime};

use attn_rt::bus::Logf;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::{clock, db};
use attnx_kernel::{Clock, Session, SessionError, Sql, SqlValue, SqliteStorage, StorageError};
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, LocalBoxFuture, ready};
use rusqlite::hooks::Wal;
use rusqlite::types::{Null, ValueRef};
use rusqlite::{Connection, ToSql, params_from_iter};
use tokio::sync::{mpsc, oneshot};

use super::session::{Kept, KeptRows};
use super::{Result, no_home_setting};
use crate::Error;
use crate::error::{cause, errors};

/// SQLite's own default for how many pages a log gathers before they go into the file.
const WAL_PAGES: c_int = 1000;

/// A chat that writes without a pause waits for the disk here, or its log grows with every page it writes: 26,000 pages in 3.3 s.
/// An answer of 46 lines a second, the fastest measured, gets to 1,600 (oma, 2026-12-28).
const WAL_PAGES_AT_MOST: c_int = 4 * WAL_PAGES;

/// The kernel's storage over a connection of attn's. A commit does not wait for the disk, as in the chat log: a crash of the
/// daemon loses nothing, and a power cut can lose the last commits.
struct File {
    db: Rc<Connection>,
}

impl Sql for File {
    fn query(&self, sql: &str, values: &[SqlValue]) -> Result<Vec<Vec<SqlValue>>, String> {
        let query = || -> rusqlite::Result<Vec<Vec<SqlValue>>> {
            let mut query = self.db.prepare_cached(sql)?;
            let columns = query.column_count();
            let values = values.iter().map(|value| -> &dyn ToSql {
                match value {
                    SqlValue::Null => &Null,
                    SqlValue::Integer(number) => number,
                    SqlValue::Text(text) => text,
                }
            });
            let rows = query.query_map(params_from_iter(values), |row| {
                (0..columns)
                    .map(|column| {
                        Ok(match row.get_ref(column)? {
                            ValueRef::Null => SqlValue::Null,
                            ValueRef::Integer(number) => SqlValue::Integer(number),
                            _ => SqlValue::Text(row.get(column)?),
                        })
                    })
                    .collect()
            })?;
            rows.collect()
        };
        query().map_err(|err| err.to_string())
    }

    fn transaction(&self, work: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let tx = self.db.unchecked_transaction();
        let tx = tx.map_err(|err| err.to_string())?;
        work()?;
        tx.commit().map_err(|err| err.to_string())
    }

    fn sync(&self) -> LocalBoxFuture<'_, Result<(), String>> {
        ready(Ok(())).boxed_local()
    }
}

struct HostClock;

impl Clock for HostClock {
    fn now(&self) -> u64 {
        let now = clock::process().now();
        let since = now.duration_since(SystemTime::UNIX_EPOCH);
        since.unwrap_or_default().as_millis() as u64
    }

    fn sleep_until(&self, time: u64) -> LocalBoxFuture<'static, ()> {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(time);
        let mut timer = clock::process().new_timer_at("chat-session", at);
        async move {
            timer.fired().await;
        }
        .boxed_local()
    }
}

fn open_file(fs: &Fs, path: &Path, wal_pages: Arc<AtomicI32>) -> rusqlite::Result<Connection> {
    let mut db = db::connect(fs, path, no_home_setting)?;
    db.pragma_update(None, "cache_size", -CACHE_KIB)?;
    db.wal_hook(Some(move |_: &mut Wal, pages| {
        wal_pages.store(pages, Ordering::Relaxed);
        Ok(())
    }))?;
    Ok(db)
}

/// Gives how many pages of the log are not in the file yet.
fn checkpoint(fs: &Fs, path: &Path) -> rusqlite::Result<c_int> {
    let db = db::connect(fs, path, no_home_setting)?;
    db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
        let (pages, done): (c_int, c_int) = (row.get(1)?, row.get(2)?);
        Ok(pages - done)
    })
}

/// One chat's session, while it is open.
struct Open {
    kept: Kept,
    db: Rc<Connection>,
    wal_pages: Arc<AtomicI32>,
    checkpoint: Option<BoxFuture<'static, ()>>,
}

impl Open {
    async fn at(chat: &str, path: &Path, holders: Rc<Holders>) -> Result<Open> {
        let wal_pages = Arc::<AtomicI32>::default();
        let (file, pages) = (path.to_path_buf(), wal_pages.clone());
        let db = files::run(move |fs| open_file(fs, &file, pages)).await?;
        Open::over(chat, db, wal_pages, holders).await
    }

    async fn over(
        chat: &str,
        db: Connection,
        wal_pages: Arc<AtomicI32>,
        holders: Rc<Holders>,
    ) -> Result<Open> {
        let db = Rc::new(db);
        let storage = SqliteStorage::open(File { db: db.clone() })?;
        let session = Session::open(storage, HostClock).await?;
        Ok(Open {
            kept: Kept::load(chat, session, holders).await?,
            db,
            wal_pages,
            checkpoint: None,
        })
    }

    /// Syncs the disk on a file thread, never on the one that has the sessions. One that fails leaves the pages in the log,
    /// where the next one finds them, and says nothing of the commits, which are stored.
    async fn checkpoint_when_due(&mut self, path: &Path, logf: &Logf) {
        let pages = self.wal_pages.load(Ordering::Relaxed);
        if pages < WAL_PAGES {
            return;
        }
        let waits = pages >= WAL_PAGES_AT_MOST;
        if let Some(mut running) = self.checkpoint.take() {
            if waits {
                running.await;
                if self.wal_pages.load(Ordering::Relaxed) < WAL_PAGES {
                    return;
                }
            } else if (&mut running).now_or_never().is_none() {
                self.checkpoint = Some(running);
                return;
            }
        }
        let (path, logf, wal_pages) = (path.to_path_buf(), logf.clone(), self.wal_pages.clone());
        let checkpoints = move |fs: &Fs| match checkpoint(fs, &path) {
            Ok(left) => wal_pages.store(left, Ordering::Relaxed),
            Err(err) => logf(format!("checkpoint {}: {err}", path.display())),
        };
        let running = files::start(checkpoints);
        match waits {
            true => running.await,
            false => self.checkpoint = Some(running.boxed()),
        }
    }

    /// Returns once no connection to the file is left. SQLite deletes the file's log by its name when it closes the last one,
    /// which must not hit a new file of that name.
    async fn close(self) {
        let _ = self.kept.close().await;
        if let Some(running) = self.checkpoint {
            running.await;
        }
        if let Some(db) = Rc::into_inner(self.db) {
            files::run(move |_| drop(db)).await;
        }
    }
}

/// Whether a session failed, and not what it was asked to keep.
pub(super) fn is_storage_failure(err: &Error) -> bool {
    let session = cause::<SessionError>(&**err);
    let has_ended = matches!(
        session,
        Some(SessionError::Failed(_) | SessionError::Closed)
    );
    has_ended || cause::<StorageError>(&**err).is_some()
}

/// Where the session of a chat is, beside the chat log.
pub(super) fn session_path(log_dir: &str, chat: &str) -> PathBuf {
    filepath::join(&[log_dir, "chat-sessions", &format!("{chat}.db")]).into()
}

/// Deletes a session that no one has open.
pub(super) fn remove_session(fs: &Fs, path: &Path) -> std::io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        match fs.remove_file(format!("{}{suffix}", path.display())) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    Ok(())
}

/// Sessions that stay open for the chats used last. 64 sessions of 10,000 rows held 199 MB, and 16 hold 54 MB. A chat past them opens
/// again in 5 ms at 1,000 rows and 35 ms at 10,000 (oma, 2026-12-28).
const OPEN_SESSIONS: usize = 16;

/// SQLite's page cache of each session. Its own default of 2 MiB held 101 MB more in 64 sessions of 10,000 rows, and an answer that
/// streams takes no less CPU with it (four pairs, oma, 2026-12-28).
const CACHE_KIB: i64 = 512;

const HOLDERS_NAME: &str = "chat-holders.db";

errors! {
    Ended = "chatlog: the thread of the chat sessions has ended";
}

/// Which chats may hold which sessions of agents, in a file beside the sessions of the chats, because no session tells of another.
/// A chat is here before its own session tells of what it holds, and stays when it lets go, so who asks looks in the chat too.
pub(super) struct Holders(Connection);

impl Holders {
    fn new(db: Connection) -> rusqlite::Result<Holders> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS holder (session TEXT NOT NULL, chat TEXT NOT NULL, PRIMARY KEY (session, chat)) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS holder_chat ON holder (chat);",
        )?;
        Ok(Holders(db))
    }

    fn of(&self, session: &str) -> rusqlite::Result<Vec<String>> {
        let chats = "SELECT chat FROM holder WHERE session = ? ORDER BY 1";
        let mut chats = self.0.prepare_cached(chats)?;
        chats.query_map([session], |row| row.get(0))?.collect()
    }

    pub(super) fn add<'a>(
        &self,
        chat: &str,
        sessions: impl IntoIterator<Item = &'a String>,
    ) -> rusqlite::Result<()> {
        let mut add = (self.0).prepare_cached("INSERT OR IGNORE INTO holder VALUES (?, ?)")?;
        for session in sessions {
            add.execute([session, chat])?;
        }
        Ok(())
    }

    fn let_go(&self, chat: &str, session: &str) -> rusqlite::Result<()> {
        let let_go = "DELETE FROM holder WHERE chat = ? AND session = ?";
        self.0.execute(let_go, [chat, session]).map(|_| ())
    }

    fn forget(&self, chat: &str) -> rusqlite::Result<()> {
        let forget = "DELETE FROM holder WHERE chat = ?";
        self.0.execute(forget, [chat]).map(|_| ())
    }
}

struct Sessions {
    log_dir: String,
    logf: Logf,
    holders: Rc<Holders>,
    /// The one used last is at the end.
    open: Vec<(String, Open)>,
}

impl Sessions {
    fn remove(&mut self, chat: &str) -> Option<Open> {
        let at = self.open.iter().position(|(open, _)| open == chat)?;
        Some(self.open.remove(at).1)
    }

    /// The chat's session, for `keep` to take back. None when it has none and is not to be made.
    async fn take(&mut self, chat: &str, makes: bool) -> Result<Option<Open>> {
        if let Some(open) = self.remove(chat) {
            return Ok(Some(open));
        }
        let path = session_path(&self.log_dir, chat);
        let file = path.clone();
        if !makes && !files::run(move |fs| fs.metadata(&file).is_ok()).await {
            return Ok(None);
        }
        Open::at(chat, &path, self.holders.clone()).await.map(Some)
    }

    async fn keep(&mut self, chat: &str, open: Open) {
        self.open.push((chat.into(), open));
        if self.open.len() > OPEN_SESSIONS {
            self.open.remove(0).1.close().await;
        }
    }

    /// Does the work on the chat's session. An error of the session ends it, and the next work opens it again from what is
    /// stored. What only reads makes no file for a chat that has none.
    async fn work(&mut self, chat: &str, changes: bool, work: Work) {
        let mut open = match self.take(chat, changes).await {
            Ok(Some(open)) => open,
            Ok(None) => return self.work_on_nothing(chat, work).await,
            Err(err) => {
                work(Err(err)).await;
                return;
            }
        };
        if !work(Ok(&mut open.kept)).await {
            open.close().await;
            return;
        }
        if changes {
            let path = session_path(&self.log_dir, chat);
            open.checkpoint_when_due(&path, &self.logf).await;
        }
        self.keep(chat, open).await;
    }

    async fn holding(&mut self, session: &str) -> Result<Vec<String>> {
        let mut holding = Vec::new();
        for chat in self.holders.of(session)? {
            let mut holds = false;
            if let Some(open) = self.take(&chat, false).await? {
                holds = open.kept.holds_session(session);
                self.keep(&chat, open).await;
            }
            match holds {
                true => holding.push(chat),
                false => self.holders.let_go(&chat, session)?,
            }
        }
        Ok(holding)
    }

    async fn work_on_nothing(&self, chat: &str, work: Work) {
        let empty = async {
            let db = in_memory()?;
            Open::over(chat, db, Arc::default(), self.holders.clone()).await
        };
        match empty.await {
            Ok(mut open) => work(Ok(&mut open.kept)).await,
            Err(err) => work(Err(err)).await,
        };
    }

    async fn forget(&mut self, chat: &str) -> Result<()> {
        if let Some(open) = self.remove(chat) {
            open.close().await;
        }
        let path = session_path(&self.log_dir, chat);
        files::run(move |fs| remove_session(fs, &path)).await?;
        Ok(self.holders.forget(chat)?)
    }

    async fn end(&mut self) {
        for (_, open) in self.open.drain(..) {
            open.close().await;
        }
    }
}

type Answer<T> = oneshot::Sender<T>;

/// Work on a session, or on the error that kept it from opening. False when the session failed in it.
type Work = Box<dyn for<'a> FnOnce(Result<&'a mut Kept>) -> LocalBoxFuture<'a, bool> + Send>;

enum Job {
    Work {
        chat: String,
        changes: bool,
        work: Work,
    },
    Close(String, Answer<()>),
    Forget(String, Answer<Result<()>>),
    Holding(String, Answer<Result<Vec<String>>>),
    End(Answer<()>),
}

async fn serve(mut sessions: Sessions, mut jobs: mpsc::UnboundedReceiver<Job>) {
    while let Some(job) = jobs.recv().await {
        match job {
            Job::Work {
                chat,
                changes,
                work,
            } => sessions.work(&chat, changes, work).await,
            Job::Close(chat, answer) => {
                if let Some(open) = sessions.remove(&chat) {
                    open.close().await;
                }
                let _ = answer.send(());
            }
            Job::Forget(chat, answer) => {
                let _ = answer.send(sessions.forget(&chat).await);
            }
            Job::Holding(session, answer) => {
                let _ = answer.send(sessions.holding(&session).await);
            }
            Job::End(answer) => {
                sessions.end().await;
                drop(sessions);
                let _ = answer.send(());
                return;
            }
        }
    }
    sessions.end().await;
}

/// The thread that has the sessions, which cannot leave it. This handle can.
pub(super) struct Kernel(mpsc::UnboundedSender<Job>);

impl Kernel {
    pub(super) fn start(fs: &Fs, log_dir: &str, logf: Logf) -> Result<Kernel> {
        let folder = session_path(log_dir, "");
        filepath::mkdir_all(fs, &filepath::dir(&folder.to_string_lossy()), 0o700)?;
        let holders = filepath::join(&[log_dir, HOLDERS_NAME]);
        let holders = db::connect(fs, Path::new(&holders), no_home_setting)?;
        let runtime = one_thread()?;
        let (send, jobs) = mpsc::unbounded_channel();
        let log_dir = log_dir.to_string();
        let holders = Holders::new(holders)?;
        let run = move || {
            let sessions = Sessions {
                log_dir,
                logf,
                holders: Rc::new(holders),
                open: Vec::new(),
            };
            runtime.block_on(serve(sessions, jobs));
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "a session cannot leave its thread, which ends with the log"
        )]
        std::thread::Builder::new()
            .name("chat-sessions".into())
            .spawn(run)?;
        Ok(Kernel(send))
    }

    async fn ask<T>(&self, job: impl FnOnce(Answer<T>) -> Job) -> Result<T> {
        let (answer, answered) = oneshot::channel();
        let _ = self.0.send(job(answer));
        Ok(answered.await.map_err(|_| Ended)?)
    }

    async fn work<T: Send + 'static>(
        &self,
        chat: &str,
        changes: bool,
        work: impl AsyncFnOnce(&mut Kept) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let job = |answer: Answer<Result<T>>| {
            let work: Work = Box::new(move |kept| {
                async move {
                    let done = match kept {
                        Ok(kept) => work(kept).await,
                        Err(err) => Err(err),
                    };
                    let failed = done.as_ref().is_err_and(super::is_storage_failure);
                    let _ = answer.send(done);
                    !failed
                }
                .boxed_local()
            });
            Job::Work {
                chat: chat.into(),
                changes,
                work,
            }
        };
        self.ask(job).await?
    }

    pub(super) async fn read<T: Send + 'static>(
        &self,
        chat: &str,
        read: impl AsyncFnOnce(&mut Kept) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.work(chat, false, read).await
    }

    /// Runs the rules in one commit, when they changed anything, and tells the new position before the answer.
    pub(super) async fn change<T: Send + 'static>(
        &self,
        chat: &str,
        rules: impl AsyncFnOnce(&mut Kept) -> Result<(T, bool)> + Send + 'static,
        committed: impl FnOnce(i64) + Send + 'static,
    ) -> Result<T> {
        let change = async move |kept: &mut Kept| {
            let (value, position) = kept.change(rules).await?;
            if let Some(position) = position {
                committed(position);
            }
            Ok(value)
        };
        self.work(chat, true, change).await
    }

    /// Gives back the memory of the chat's session until something asks for the chat.
    pub(super) async fn close(&self, chat: &str) -> Result<()> {
        self.ask(|answer| Job::Close(chat.into(), answer)).await
    }

    /// Deletes the chat's session.
    pub(super) async fn forget(&self, chat: &str) -> Result<()> {
        self.ask(|answer| Job::Forget(chat.into(), answer)).await?
    }

    pub(super) async fn holding(&self, session: &str) -> Result<Vec<String>> {
        let job = |answer| Job::Holding(session.into(), answer);
        self.ask(job).await?
    }

    /// Returns once every session is closed. Nothing may be asked after it.
    pub(super) async fn end(&self) {
        let _ = self.ask(Job::End).await;
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "it stays on the thread that asks for it"
)]
fn in_memory() -> rusqlite::Result<Connection> {
    Connection::open_in_memory()
}

fn one_thread() -> std::io::Result<tokio::runtime::Runtime> {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_time().build()
}

/// The rows of a chat whose session another process may have open. Blocks its thread, which may have no runtime. None when the
/// chat has no session.
pub fn rows_in_session(fs: &Fs, log_dir: &str, chat: &str) -> Result<Option<KeptRows>> {
    let path = session_path(log_dir, chat);
    if fs.metadata(&path).is_err() {
        return Ok(None);
    }
    let db = open_file(fs, &path, Arc::default())?;
    let holders = Rc::new(Holders::new(in_memory()?)?);
    let read = async {
        let open = Open::over(chat, db, Arc::default(), holders).await?;
        open.kept.rows().await
    };
    one_thread()?.block_on(read).map(Some)
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, clippy::print_stdout)]
mod tests {
    use attn_rt::files::here;
    use attnx_storage_tests::{CASES, check_sql};
    use tempfile::TempDir;

    use super::*;

    fn new_file() -> (TempDir, File) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("session.db");
        let db = here(|fs| open_file(fs, &path, Arc::default())).unwrap();
        (folder, File { db: Rc::new(db) })
    }

    #[test]
    fn a_session_file_keeps_what_the_kernel_expects_of_sql() {
        check_sql(&new_file().1);
    }

    #[tokio::test]
    async fn a_session_file_passes_each_case_that_attnx_has_for_a_storage() {
        for case in CASES {
            println!("{}", case.name);
            let (_folder, file) = new_file();
            case.run(&SqliteStorage::open(file).unwrap()).await;
        }
    }
}
