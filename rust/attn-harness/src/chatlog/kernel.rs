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
use rusqlite::{Connection, ToSql, Transaction, params_from_iter};
use tokio::sync::{mpsc, oneshot};

use super::writer::{Changes, Kept, Rows, Touched};
use super::{Result, no_home_setting};
use crate::Error;
use crate::error::cause;

/// SQLite's own default for how many pages a log gathers before they go into the file.
const WAL_PAGES: c_int = 1000;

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
    db.wal_hook(Some(move |_: &mut Wal, pages| {
        wal_pages.store(pages, Ordering::Relaxed);
        Ok(())
    }))?;
    Ok(db)
}

fn checkpoint(fs: &Fs, path: &Path) -> rusqlite::Result<()> {
    let db = db::connect(fs, path, no_home_setting)?;
    db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
}

/// One chat's session, while it is open.
struct Open {
    kept: Kept,
    db: Rc<Connection>,
    wal_pages: Arc<AtomicI32>,
    checkpoint: Option<BoxFuture<'static, ()>>,
}

impl Open {
    async fn at(path: &Path) -> Result<Open> {
        let wal_pages = Arc::<AtomicI32>::default();
        let (file, pages) = (path.to_path_buf(), wal_pages.clone());
        let db = Rc::new(files::run(move |fs| open_file(fs, &file, pages)).await?);
        let storage = SqliteStorage::open(File { db: db.clone() })?;
        Ok(Open {
            kept: Kept::load(Session::open(storage, HostClock).await?).await?,
            db,
            wal_pages,
            checkpoint: None,
        })
    }

    /// Syncs the disk on a file thread, never on the one that has the sessions. One that fails leaves the pages in the log,
    /// where the next one finds them, and says nothing of the commits, which are stored.
    fn checkpoint_when_due(&mut self, path: &Path, logf: &Logf) {
        if self.wal_pages.load(Ordering::Relaxed) < WAL_PAGES {
            return;
        }
        if let Some(mut running) = self.checkpoint.take()
            && (&mut running).now_or_never().is_none()
        {
            self.checkpoint = Some(running);
            return;
        }
        let (path, logf) = (path.to_path_buf(), logf.clone());
        let checkpoints = move |fs: &Fs| {
            if let Err(err) = checkpoint(fs, &path) {
                logf(format!("checkpoint {}: {err}", path.display()));
            }
        };
        self.checkpoint = Some(files::start(checkpoints).boxed());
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

/// 2026-12-28 on oma: an open session of a short chat held 230 kB and three files. More chats than this do not work at once.
const OPEN_SESSIONS: usize = 64;

struct Sessions {
    log_dir: String,
    logf: Logf,
    /// The one used last is at the end.
    open: Vec<(String, Open)>,
}

impl Sessions {
    fn remove(&mut self, chat: &str) -> Option<Open> {
        let at = self.open.iter().position(|(open, _)| open == chat)?;
        Some(self.open.remove(at).1)
    }

    async fn opened(&mut self, chat: &str) -> Result<Open> {
        match self.remove(chat) {
            Some(open) => Ok(open),
            None => Open::at(&session_path(&self.log_dir, chat)).await,
        }
    }

    async fn leave_open(&mut self, chat: &str, open: Open) {
        self.open.push((chat.into(), open));
        if self.open.len() > OPEN_SESSIONS {
            self.open.remove(0).1.close().await;
        }
    }

    async fn keep(&mut self, chat: &str, changes: Changes) -> Result<bool> {
        let open = self.opened(chat).await?;
        if !open.kept.continues_in(&changes) {
            open.close().await;
            return Ok(false);
        }
        self.take(chat, open, changes).await.map(|()| true)
    }

    /// An error ends the session, and the next commit opens it again from what is stored.
    async fn take(&mut self, chat: &str, mut open: Open, changes: Changes) -> Result<()> {
        if let Err(err) = open.kept.keep(changes).await {
            open.close().await;
            return Err(err.into());
        }
        open.checkpoint_when_due(&session_path(&self.log_dir, chat), &self.logf);
        self.leave_open(chat, open).await;
        Ok(())
    }

    async fn begin(&mut self, chat: &str, whole: Changes) -> Result<()> {
        self.close(chat).await;
        let path = session_path(&self.log_dir, chat);
        let file = path.clone();
        let removed = files::run(move |fs| remove_session(fs, &file)).await;
        removed.map_err(|err| StorageError::Failed(err.to_string()))?;
        let open = Open::at(&path).await?;
        self.take(chat, open, whole).await
    }

    async fn rows(&mut self, chat: &str) -> Result<Rows> {
        let open = self.opened(chat).await?;
        let rows = open.kept.rows().await;
        self.leave_open(chat, open).await;
        Ok(rows?)
    }

    async fn end(&mut self) {
        for (_, open) in self.open.drain(..) {
            open.close().await;
        }
    }

    async fn close(&mut self, chat: &str) {
        if let Some(open) = self.remove(chat) {
            open.close().await;
        }
    }
}

type Answer<T> = oneshot::Sender<T>;

enum Job {
    Keep(String, Changes, Answer<Result<bool>>),
    Begin(String, Changes, Answer<Result<()>>),
    Rows(String, Answer<Result<Rows>>),
    Close(String, Answer<()>),
    End(Answer<()>),
}

async fn serve(log_dir: String, logf: Logf, mut jobs: mpsc::UnboundedReceiver<Job>) {
    let mut sessions = Sessions {
        log_dir,
        logf,
        open: Vec::new(),
    };
    while let Some(job) = jobs.recv().await {
        match job {
            Job::Keep(chat, changes, answer) => {
                let _ = answer.send(sessions.keep(&chat, changes).await);
            }
            Job::Begin(chat, whole, answer) => {
                let _ = answer.send(sessions.begin(&chat, whole).await);
            }
            Job::Rows(chat, answer) => {
                let _ = answer.send(sessions.rows(&chat).await);
            }
            Job::Close(chat, answer) => {
                sessions.close(&chat).await;
                let _ = answer.send(());
            }
            Job::End(answer) => {
                sessions.end().await;
                let _ = answer.send(());
                return;
            }
        }
    }
    sessions.end().await;
}

/// The thread that has the sessions, which cannot leave it. This handle can. The writer of the chat log waits for its answers,
/// so it is asked from there alone.
pub(super) struct Kernel(mpsc::UnboundedSender<Job>);

impl Kernel {
    pub(super) fn start(fs: &Fs, log_dir: &str, logf: Logf) -> Result<Kernel> {
        let folder = session_path(log_dir, "");
        filepath::mkdir_all(fs, &filepath::dir(&folder.to_string_lossy()), 0o700)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        let (send, jobs) = mpsc::unbounded_channel();
        let sessions = log_dir.to_string();
        #[expect(
            clippy::disallowed_methods,
            reason = "a session cannot leave its thread, which ends with the log"
        )]
        std::thread::Builder::new()
            .name("chat-sessions".into())
            .spawn(move || runtime.block_on(serve(sessions, logf, jobs)))?;
        Ok(Kernel(send))
    }

    fn ask<T>(&self, job: impl FnOnce(Answer<T>) -> Job) -> Result<T> {
        let (answer, answered) = oneshot::channel();
        let _ = self.0.send(job(answer));
        let answered = answered.blocking_recv();
        Ok(answered.map_err(|_| "chatlog: the thread of the chat sessions has ended")?)
    }

    /// Puts what a transaction of the chat log changed into the chat's session, in one commit. A session that did not take the
    /// change before this one, or that is not there yet, is made anew from all that the log has.
    pub(super) fn keep(&self, tx: &Transaction, chat: &str, touched: &Touched) -> Result<()> {
        let changes = Changes::touched(tx, chat, touched)?;
        if !self.ask(|answer| Job::Keep(chat.into(), changes, answer))?? {
            let whole = Changes::whole(tx, chat)?;
            self.ask(|answer| Job::Begin(chat.into(), whole, answer))??;
        }
        Ok(())
    }

    pub(super) fn rows(&self, chat: &str) -> Result<Rows> {
        self.ask(|answer| Job::Rows(chat.into(), answer))?
    }

    /// Returns once every session is closed. Nothing may be asked after it.
    pub(super) async fn end(&self) {
        let (answer, ended) = oneshot::channel();
        let _ = self.0.send(Job::End(answer));
        let _ = ended.await;
    }

    pub(super) fn close(&self, chat: &str) -> Result<()> {
        self.ask(|answer| Job::Close(chat.into(), answer))
    }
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
