//! attnx's kernel over attn's own SQLite, and the one thread that has its sessions.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, SystemTime};

use attn_rt::bus::Logf;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::process::hand_back_freed_memory;
use attn_rt::{clock, db, pausepoint};
use attnx_kernel::{Clock, Session, SessionError, Sql, SqlValue, SqliteStorage, StorageError};
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, LocalBoxFuture, ready};
use rusqlite::hooks::Wal;
use rusqlite::types::{Null, ValueRef};
use rusqlite::{Connection, ErrorCode, ToSql, Transaction, TransactionBehavior, params_from_iter};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, Notify, mpsc, oneshot};
use tokio::task::{JoinHandle, spawn_local};

use super::convert::{Unconverted, convert, unconverted_path};
use super::session::{Kept, KeptRows, agent_sessions};
use super::tasks::{AgentWork, Asked, Drives, Hands, Shelf};
use super::{Result, no_home_setting};
use crate::Error;
use crate::error::{cause, errors};

/// SQLite's own default for how many pages a log gathers before they go into the file.
const WAL_PAGES: c_int = 1000;

/// A chat that writes without a pause waits for the disk here, or its log grows with every page it writes: 26,000 pages in 3.3 s.
/// An answer of 46 lines a second and a turn of 60 tool rounds with a line every 2 ms get to 1,130 (ai-sandbox, 2026-12-28).
const WAL_PAGES_AT_MOST: c_int = 4 * WAL_PAGES;

/// The kernel's storage over a connection of attn's. A commit does not wait for the disk, as in the chat log: a crash of the
/// daemon loses nothing, and a power cut can lose the last commits.
struct File {
    db: Rc<Connection>,
    begins: TransactionBehavior,
}

fn sqlite_error(err: rusqlite::Error) -> StorageError {
    match err.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
            StorageError::Corrupt(err.to_string())
        }
        _ => StorageError::Failed(err.to_string()),
    }
}

impl Sql for File {
    fn query(&self, sql: &str, values: &[SqlValue]) -> Result<Vec<Vec<SqlValue>>, StorageError> {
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
        query().map_err(sqlite_error)
    }

    fn transaction(
        &self,
        work: &mut dyn FnMut() -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let tx = Transaction::new_unchecked(&self.db, self.begins);
        let tx = tx.map_err(sqlite_error)?;
        work()?;
        tx.commit().map_err(sqlite_error)
    }

    fn sync(&self) -> LocalBoxFuture<'_, Result<(), StorageError>> {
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

/// How much a session's log holds.
#[derive(Default)]
struct WalPages {
    all: AtomicI32,
    /// Those that are in the file too.
    moved: AtomicI32,
    /// The last checkpoint may have left some that came while it ran.
    may_have_rest: AtomicBool,
}

impl WalPages {
    fn committed(&self, all: c_int) {
        self.all.store(all, Ordering::Relaxed);
        let began_again = all < self.moved.load(Ordering::Relaxed);
        if began_again {
            self.moved.store(0, Ordering::Relaxed);
        }
    }

    fn are_too_many(&self) -> bool {
        self.are_due() && self.all.load(Ordering::Relaxed) >= WAL_PAGES_AT_MOST
    }

    /// True once after each checkpoint that commits overtook.
    fn take_rest(&self) -> bool {
        let moved = self.moved.load(Ordering::Relaxed);
        moved > 0
            && self.all.load(Ordering::Relaxed) > moved
            && self.may_have_rest.swap(false, Ordering::Relaxed)
    }

    fn are_due(&self) -> bool {
        self.all.load(Ordering::Relaxed) - self.moved.load(Ordering::Relaxed) >= WAL_PAGES
    }
}

fn open_file(fs: &Fs, path: &Path, wal: Arc<WalPages>) -> rusqlite::Result<Connection> {
    let mut db = db::connect(fs, path, no_home_setting)?;
    db.pragma_update(None, "cache_size", -CACHE_KIB)?;
    db.wal_hook(Some(move |_: &mut Wal, pages| {
        wal.committed(pages);
        Ok(())
    }))?;
    Ok(db)
}

/// Gives how many pages of the log are in the file.
fn checkpoint(fs: &Fs, path: &Path) -> rusqlite::Result<c_int> {
    let db = db::connect(fs, path, no_home_setting)?;
    db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| row.get(2))
}

async fn session_over(
    db: Connection,
    begins: TransactionBehavior,
) -> Result<(Session, Rc<Connection>)> {
    let db = Rc::new(db);
    let file = File {
        db: db.clone(),
        begins,
    };
    let storage = SqliteStorage::open(file).map_err(|err| match err {
        StorageError::NewerSchema { .. } => Error::from(NewerSchema),
        other => other.into(),
    })?;
    Ok((Session::open(storage, HostClock).await?, db))
}

/// A session at the path, with the connection that it uses.
pub(super) async fn new_session(fs: &Fs, path: &Path) -> Result<(Session, Rc<Connection>)> {
    let db = open_file(fs, path, Arc::default())?;
    session_over(db, TransactionBehavior::Immediate).await
}

/// Moves the pages of a session's log into its file, for all who commit to the session.
pub(super) struct Checkpoints {
    path: PathBuf,
    logf: Logf,
    wal: Arc<WalPages>,
    running: Mutex<Option<BoxFuture<'static, ()>>>,
}

impl Checkpoints {
    fn new(path: &Path, logf: &Logf) -> Checkpoints {
        Checkpoints {
            path: path.to_path_buf(),
            logf: logf.clone(),
            wal: Arc::default(),
            running: Mutex::default(),
        }
    }

    /// For a commit that others follow at once.
    pub(super) async fn wait_when_too_many(&self) {
        if self.wal.are_too_many() {
            self.run_when_due().await;
        }
    }

    /// For the thread that has the sessions, where a wait for the disk would hold up every chat.
    fn start_when_due(&self) {
        let Ok(mut running) = self.running.try_lock() else {
            return;
        };
        forget_ended(&mut running);
        if running.is_none() && self.wal.are_due() {
            *running = Some(self.start(true));
        }
    }

    /// Syncs the disk on a file thread, never on the one that has the sessions. One that fails leaves the pages in the log,
    /// where the next one finds them, and says nothing of the commits, which are stored. SQLite writes the log from its start
    /// again only when no commit came in while this ran, so it goes after the last commit of a piece of work, and the next one
    /// waits while the few pages that came in meanwhile are moved.
    pub(super) async fn run_when_due(&self) {
        let mut running = self.running.lock().await;
        forget_ended(&mut running);
        let moves_rest = running.is_none() && self.wal.take_rest();
        if !moves_rest && !self.wal.are_due() {
            return;
        }
        let waits = moves_rest || self.wal.are_too_many();
        if let Some(runs) = running.as_mut() {
            if !waits {
                return;
            }
            runs.await;
            *running = None;
            if !self.wal.are_due() {
                return;
            }
        }
        let started = running.insert(self.start(!moves_rest));
        if waits {
            started.await;
            *running = None;
        }
    }

    fn start(&self, may_have_rest: bool) -> BoxFuture<'static, ()> {
        self.wal
            .may_have_rest
            .store(may_have_rest, Ordering::Relaxed);
        let (path, logf, wal) = (self.path.clone(), self.logf.clone(), self.wal.clone());
        let checkpoints = move |fs: &Fs| match checkpoint(fs, &path) {
            Ok(moved) => {
                pausepoint::at_blocking(SESSION_CHECKPOINTED);
                wal.moved.store(moved, Ordering::Relaxed);
            }
            Err(err) => logf(format!("checkpoint {}: {err}", path.display())),
        };
        files::start(checkpoints).boxed()
    }

    async fn end(&self) {
        if let Some(runs) = self.running.lock().await.take() {
            runs.await;
        }
    }
}

fn forget_ended(running: &mut Option<BoxFuture<'static, ()>>) {
    if let Some(runs) = running.as_mut()
        && runs.now_or_never().is_some()
    {
        *running = None;
    }
}

/// One chat's session, while it is open.
struct Open {
    session: Session,
    shelf: Rc<Shelf>,
    /// The work of its tasks that goes on beside other work.
    driving: Vec<JoinHandle<()>>,
    db: Rc<Connection>,
    checkpoints: Rc<Checkpoints>,
    used: SystemTime,
}

impl Open {
    async fn at(chat: &str, path: &Path, logf: &Logf) -> Result<Open> {
        let checkpoints = Checkpoints::new(path, logf);
        let (file, pages) = (path.to_path_buf(), checkpoints.wal.clone());
        let db = files::run(move |fs| open_file(fs, &file, pages)).await?;
        Open::over(chat, db, checkpoints).await
    }

    async fn over(chat: &str, db: Connection, checkpoints: Checkpoints) -> Result<Open> {
        let (session, db) = session_over(db, TransactionBehavior::Immediate).await?;
        let kept = Kept::load(chat, session.clone(), db.clone(), true).await?;
        Ok(Open {
            shelf: Rc::new(Shelf::new(kept)),
            session,
            driving: Vec::new(),
            db,
            checkpoints: Rc::new(checkpoints),
            used: clock::process().now(),
        })
    }

    fn is_busy(&self) -> bool {
        self.shelf.is_busy()
    }

    /// Returns once no connection to the file is left. SQLite deletes the file's log by its name when it closes the last one,
    /// which must not hit a new file of that name.
    async fn close(self) {
        let _ = self.session.close().await;
        for driving in self.driving {
            driving.abort();
            let _ = driving.await;
        }
        drop((self.session, self.shelf));
        self.checkpoints.end().await;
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
        Some(SessionError::Failed(_) | SessionError::Corrupt(_) | SessionError::Closed)
    );
    has_ended
        || cause::<StorageError>(&**err).is_some()
        || cause::<NewerSchema>(&**err).is_some()
        || cause::<StorageFailed>(&**err).is_some()
        || cause::<NotConverted>(&**err).is_some()
}

/// The folder beside attn.db that has the sessions of the chats.
pub const SESSIONS_NAME: &str = "chat-sessions";

pub(super) fn session_folder(dir: &str) -> String {
    filepath::join(&[dir, SESSIONS_NAME])
}

pub(super) const SESSION: &str = ".db";

pub(super) fn session_path(dir: &str, chat: &str) -> PathBuf {
    filepath::join(&[&session_folder(dir), &format!("{chat}{SESSION}")]).into()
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

/// A session that nothing asked for in this time closes. The time is chosen between two measured sides: 16 chats of 10,000 rows
/// hold 91 MB, and one opens again in 21 to 58 ms (oma, 2026-12-28).
const UNUSED_FOR: Duration = Duration::from_mins(10);

pub const UNUSED_SESSION_TIMER: &str = "chat-session-unused";
pub const UNUSED_SESSION_CLOSED: &str = "chat-session-unused-closed";
pub const SESSION_CHECKPOINTED: &str = "chat-session-checkpointed";
pub const TASK_ASKED: &str = "chat-task-asked";

/// SQLite's page cache of each session. Its own default of 2 MiB held 101 MB more in 64 sessions of 10,000 rows, and an answer that
/// streams takes no less CPU with it (four pairs, oma, 2026-12-28).
const CACHE_KIB: i64 = 512;

errors! {
    Ended = "chatlog: the thread of the chat sessions has ended";
}

/// The chat is still in the chat log.
#[derive(Clone, Debug)]
struct NotConverted(String);

impl std::fmt::Display for NotConverted {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let why = &self.0;
        write!(
            to,
            "attn could not move this chat to its new storage, and tries again when it starts: {why}"
        )
    }
}

impl std::error::Error for NotConverted {}

/// The chat was written by a newer schema than this build understands.
#[derive(Clone, Debug)]
struct NewerSchema;

impl std::fmt::Display for NewerSchema {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("A newer version of attn wrote this chat. Update attn to open it.")
    }
}

impl std::error::Error for NewerSchema {}

/// The storage of the chat failed before, in these words.
#[derive(Clone, Debug)]
struct StorageFailed(String);

impl std::fmt::Display for StorageFailed {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.0)
    }
}

impl std::error::Error for StorageFailed {}

struct Sessions {
    dir: String,
    logf: Logf,
    unconverted: Unconverted,
    /// The sessions of agents that each chat goes on in, of those that were open. No session tells of another, so the first
    /// question of who holds one opens the others.
    holders: BTreeMap<String, BTreeSet<String>>,
    has_all_holders: bool,
    /// Why the storage of a chat failed, until something is asked of the chat.
    failed: BTreeMap<String, String>,
    /// The one used last is at the end.
    open: Vec<(String, Open)>,
    /// Told when a task has ended or rests, which can leave a session that may close.
    rested: Rc<Notify>,
}

impl Sessions {
    fn remove(&mut self, chat: &str) -> Option<Open> {
        let at = self.open.iter().position(|(open, _)| open == chat)?;
        Some(self.open.remove(at).1)
    }

    /// The chat's session, for `keep` to take back. None when it has none and is not to be made.
    async fn take(&mut self, chat: &str, makes: bool) -> Result<Option<Open>> {
        if let Some(open) = self.remove(chat) {
            let Some(why) = open.shelf.over() else {
                return Ok(Some(open));
            };
            open.close().await;
            self.failed.insert(chat.into(), why);
        }
        if let Some(why) = self.failed.get(chat) {
            return Err(StorageFailed(why.clone()).into());
        }
        if let Some(why) = self.unconverted.get(chat) {
            return Err(NotConverted(why.clone()).into());
        }
        let path = session_path(&self.dir, chat);
        let file = path.clone();
        if !makes && !files::run(move |fs| fs.metadata(&file).is_ok()).await {
            return Ok(None);
        }
        let opened = Open::at(chat, &path, &self.logf).await;
        if let Err(err) = &opened
            && super::is_storage_failure(err)
        {
            self.failed.insert(chat.into(), err.to_string());
        }
        opened.map(Some)
    }

    async fn retry(&mut self, chat: &str) {
        if let Some(open) = self.remove(chat) {
            match open.shelf.over() {
                Some(_) => open.close().await,
                None => self.open.push((chat.into(), open)),
            }
        }
        self.failed.remove(chat);
    }

    async fn keep(&mut self, chat: &str, mut open: Open) {
        let held = open.shelf.kept.lock().await.agent_sessions();
        self.holders.insert(chat.into(), held);
        open.driving.retain(|driving| !driving.is_finished());
        open.used = clock::process().now();
        self.open.push((chat.into(), open));
        self.close_surplus().await;
    }

    async fn close_surplus(&mut self) {
        while self.open.len() > OPEN_SESSIONS && self.oldest().is_some() {
            self.close_oldest().await;
        }
    }

    /// The session used longest ago that no task goes on in.
    fn oldest(&self) -> Option<usize> {
        self.open.iter().position(|(_, open)| !open.is_busy())
    }

    async fn close_oldest(&mut self) {
        if let Some(at) = self.oldest() {
            self.open.remove(at).1.close().await;
        }
    }

    /// Returns once the oldest session was not used for a while. Never when none can close.
    async fn oldest_is_unused(&self) {
        let Some((_, oldest)) = self.oldest().map(|at| &self.open[at]) else {
            return std::future::pending().await;
        };
        let at = oldest.used + UNUSED_FOR;
        let mut timer = clock::process().new_timer_at(UNUSED_SESSION_TIMER, at);
        timer.fired().await;
    }

    /// Does the work on the chat's session. An error of its storage ends the session, and all that follows gets that error until
    /// something is asked of the chat. What only reads makes no file for a chat that has none.
    async fn work(&mut self, chat: &str, changes: bool, work: Work) {
        let open = match self.take(chat, changes).await {
            Ok(Some(open)) => open,
            Ok(None) => return self.work_on_nothing(chat, work).await,
            Err(err) => {
                let _ = work(Err(err)).await;
                return;
            }
        };
        let mut kept = open.shelf.kept.clone().lock_owned().await;
        let done = work(Ok(&mut kept)).await;
        drop(kept);
        if let Err(why) = done {
            open.close().await;
            self.failed.insert(chat.into(), why);
            return;
        }
        if changes {
            open.checkpoints.start_when_due();
        }
        self.keep(chat, open).await;
    }

    /// Has a task of the chat do what was asked, beside other work.
    async fn begin(&mut self, chat: &str, begins: Begins) {
        let Begins {
            asked,
            runtime,
            work,
            tell,
            answer,
        } = begins;
        let mut open = match self.take(chat, asked.is_some()).await {
            Ok(Some(open)) => open,
            Ok(None) => {
                let _ = answer.send(Ok(()));
                return;
            }
            Err(err) => {
                let _ = answer.send(Err(err));
                return;
            }
        };
        let drives = Drives {
            session: open.session.clone(),
            shelf: open.shelf.clone(),
            checkpoints: open.checkpoints.clone(),
            runtime,
        };
        let tell = Rc::new(tell);
        let handed = open.shelf.is_handed_to(Hands { work, tell });
        match drives.begin(asked).await {
            Ok(_) if !open.is_busy() => {
                let _ = answer.send(Ok(()));
            }
            Ok(begun) => {
                let (waits, rested) = (drives.clone(), self.rested.clone());
                let held = open.shelf.is_draining().then(|| clock::process().hold());
                if begun.needs_drive {
                    open.driving.push(on_this_thread(drives.drive()));
                }
                open.driving.push(on_this_thread(async move {
                    let asked = async { answer.send(waits.finishes(&begun).await) };
                    let read = async {
                        waits.drains_rest(&begun).await;
                        drop(held);
                    };
                    let _ = tokio::join!(asked, read);
                    waits.all_beside_end().await;
                    rested.notify_one();
                    drop(handed);
                }));
            }
            Err(err) => {
                let failed = super::is_storage_failure(&err).then(|| err.to_string());
                let _ = answer.send(Err(err));
                if let Some(why) = failed {
                    open.close().await;
                    self.failed.insert(chat.into(), why);
                    return;
                }
            }
        }
        self.keep(chat, open).await;
    }

    async fn holding(&mut self, session: &str) -> Vec<String> {
        if !self.has_all_holders {
            self.find_holders().await;
            self.has_all_holders = true;
        }
        let chats = self.holders.iter();
        let holding = chats.filter(|(_, sessions)| sessions.contains(session));
        holding.map(|(chat, _)| chat.clone()).collect()
    }

    /// A chat that cannot be read holds nothing until it can.
    async fn find_holders(&mut self) {
        let folder = session_folder(&self.dir);
        let files = files::run(move |fs| fs.list(folder)).await;
        let files = files.unwrap_or_else(|err| {
            (self.logf)(format!("list the chat sessions: {err}"));
            Vec::new()
        });
        for path in files {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let Some(chat) = name.strip_suffix(SESSION) else {
                continue;
            };
            if self.holders.contains_key(chat) {
                continue;
            }
            match held_by(&path).await {
                Ok(sessions) => {
                    self.holders.insert(chat.into(), sessions);
                }
                Err(err) => (self.logf)(format!("chat {chat}: find what it holds: {err}")),
            }
        }
    }

    async fn work_on_nothing(&self, chat: &str, work: Work) {
        let empty = async {
            let db = in_memory()?;
            let checkpoints = Checkpoints::new(Path::new(""), &self.logf);
            Open::over(chat, db, checkpoints).await
        };
        let _ = match empty.await {
            Ok(open) => work(Ok(&mut *open.shelf.kept.lock().await)).await,
            Err(err) => work(Err(err)).await,
        };
    }

    async fn forget(&mut self, chat: &str) -> Result<()> {
        if let Some(open) = self.remove(chat) {
            open.close().await;
        }
        let path = session_path(&self.dir, chat);
        files::run(move |fs| remove_session(fs, &path)).await?;
        self.holders.remove(chat);
        self.failed.remove(chat);
        if self.unconverted.contains_key(chat) {
            let marker = unconverted_path(&self.dir, chat);
            files::run(move |fs| fs.remove_file(marker)).await?;
            self.unconverted.remove(chat);
        }
        Ok(())
    }

    async fn end(&mut self) {
        for (_, open) in self.open.drain(..) {
            open.close().await;
        }
    }
}

async fn held_by(path: &Path) -> Result<BTreeSet<String>> {
    let path = path.to_path_buf();
    let db = files::run(move |fs| open_file(fs, &path, Arc::default())).await?;
    let (session, db) = session_over(db, TransactionBehavior::Immediate).await?;
    let held = agent_sessions(&session).await;
    session.close().await?;
    drop(session);
    if let Some(db) = Rc::into_inner(db) {
        files::run(move |_| drop(db)).await;
    }
    held
}

type Answer<T> = oneshot::Sender<T>;

/// Work on a session, or on the error that kept it from opening. An error is why the session's storage failed in it.
type Work =
    Box<dyn for<'a> FnOnce(Result<&'a mut Kept>) -> LocalBoxFuture<'a, Result<(), String>> + Send>;

struct Begins {
    /// None for what the last daemon left.
    asked: Option<Asked>,
    runtime: Handle,
    work: Arc<dyn AgentWork>,
    tell: Box<dyn Fn(i64) + Send>,
    answer: Answer<Result<()>>,
}

enum Job {
    Work {
        chat: String,
        changes: bool,
        work: Work,
    },
    Begin(String, Begins),
    Retry(String),
    Forget(String, Answer<Result<()>>),
    Holding(String, Answer<Vec<String>>),
    End(Answer<()>),
}

fn on_this_thread(work: impl Future<Output = ()> + 'static) -> JoinHandle<()> {
    #[expect(
        clippy::disallowed_methods,
        reason = "a session cannot leave its thread, and aborts what drives it as it closes"
    )]
    spawn_local(work)
}

async fn serve(mut sessions: Sessions, mut jobs: mpsc::UnboundedReceiver<Job>) {
    loop {
        let job = tokio::select! {
            biased;
            () = sessions.rested.notified() => {
                sessions.close_surplus().await;
                continue;
            }
            job = jobs.recv() => job,
            () = sessions.oldest_is_unused() => {
                sessions.close_oldest().await;
                hand_back_freed_memory();
                pausepoint::at_blocking(UNUSED_SESSION_CLOSED);
                continue;
            }
        };
        let Some(job) = job else { break };
        match job {
            Job::Work {
                chat,
                changes,
                work,
            } => sessions.work(&chat, changes, work).await,
            Job::Begin(chat, begins) => sessions.begin(&chat, begins).await,
            Job::Retry(chat) => sessions.retry(&chat).await,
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
    /// Blocks its thread while it moves the chats that are still in the chat log.
    pub(super) fn start(fs: &Fs, dir: &str, logf: Logf) -> Result<Kernel> {
        filepath::mkdir_all(fs, &session_folder(dir), 0o700)?;
        #[expect(
            clippy::disallowed_methods,
            reason = "the thread that opens the log can have a runtime, and a session needs one of its own"
        )]
        let converted = std::thread::scope(|scope| {
            let converts = scope.spawn(|| convert(fs, dir, &logf));
            converts
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        });
        let unconverted = converted?;
        let runtime = one_thread()?;
        let (send, jobs) = mpsc::unbounded_channel();
        let dir = dir.to_string();
        let run = move || {
            let sessions = Sessions {
                dir,
                logf,
                unconverted,
                holders: BTreeMap::new(),
                has_all_holders: false,
                failed: BTreeMap::new(),
                open: Vec::new(),
                rested: Rc::default(),
            };
            #[expect(
                clippy::disallowed_types,
                reason = "a session cannot leave its thread, which ends with the log"
            )]
            let local = tokio::task::LocalSet::new();
            runtime.block_on(local.run_until(serve(sessions, jobs)));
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
                    let failed = done.as_ref().err();
                    let failed = failed.filter(|err| super::is_storage_failure(err));
                    let failed = failed.map(ToString::to_string);
                    let _ = answer.send(done);
                    failed.map_or(Ok(()), Err)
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

    /// Returns once a task of the chat has done what was asked, with the error that it failed with.
    pub(super) async fn run(
        &self,
        chat: &str,
        asked: Option<Asked>,
        work: Arc<dyn AgentWork>,
        tell: impl Fn(i64) + Send + 'static,
    ) -> Result<()> {
        let runtime = Handle::current();
        let job = |answer| {
            let begins = Begins {
                asked,
                runtime,
                work,
                tell: Box::new(tell),
                answer,
            };
            Job::Begin(chat.into(), begins)
        };
        self.ask(job).await?
    }

    /// Lets the next work on the chat try its storage again after it failed.
    pub(super) fn retry(&self, chat: &str) {
        let _ = self.0.send(Job::Retry(chat.into()));
    }

    /// Deletes the chat's session.
    pub(super) async fn forget(&self, chat: &str) -> Result<()> {
        self.ask(|answer| Job::Forget(chat.into(), answer)).await?
    }

    pub(super) async fn holding(&self, session: &str) -> Result<Vec<String>> {
        let job = |answer| Job::Holding(session.into(), answer);
        self.ask(job).await
    }

    /// Returns once every session is closed. Nothing may be asked after it.
    pub(super) async fn end(&self) {
        let _ = self.ask(Job::End).await;
    }
}

fn in_memory() -> rusqlite::Result<Connection> {
    #[expect(
        clippy::disallowed_methods,
        reason = "it stays on the thread that asks for it"
    )]
    Connection::open_in_memory()
}

pub(super) fn one_thread() -> std::io::Result<tokio::runtime::Runtime> {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all().build()
}

/// The rows of a chat whose session another process may have open. Blocks its thread, which may have no runtime. None when the
/// chat has no session.
pub fn rows_in_session(fs: &Fs, dir: &str, chat: &str) -> Result<Option<KeptRows>> {
    let path = session_path(dir, chat);
    if fs.metadata(&path).is_err() {
        return Ok(None);
    }
    let db = open_file(fs, &path, Arc::default())?;
    let read = async {
        let (session, db) = session_over(db, TransactionBehavior::Deferred).await?;
        let _one_commit = db.unchecked_transaction()?;
        Kept::load(chat, session, db.clone(), false)
            .await?
            .rows()
            .await
    };
    one_thread()?.block_on(read).map(Some)
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_methods,
        reason = "test code exercises runtime and filesystem primitives directly"
    )]

    use attn_rt::files::here;
    use attnx_storage_tests::{CASES, check_sql};
    use tempfile::TempDir;

    use super::*;

    fn new_file() -> (TempDir, File) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("session.db");
        let db = here(|fs| open_file(fs, &path, Arc::default())).unwrap();
        let file = File {
            db: Rc::new(db),
            begins: TransactionBehavior::Immediate,
        };
        (folder, file)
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
