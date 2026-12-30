//! The attnsync engine, which runs inside the daemon. Every call into it goes through `SyncEngine::call`, so that a panic of
//! the engine ends the engine and not the daemon.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::PanicHookInfo;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_rt::{CancelCtx, CancelGuard, Lifetime, files};
use attnsync_clock::Random;
use attnsync_disk::{IgnoreRule, RealDisk};
use attnsync_engine::{
    AuditError, AuditFound, ClosedFolder, Engine, EngineConfig, FolderSpec, FolderState,
    FreezeRefused, Frozen, GoEra, GoIndex, MoveError, RoleSpec, SyncState, catch_in, go_device_id,
    is_catching, panic_message,
};
use attnsync_kernel::MachineTag;
use attnsync_link::{Ended, Link, Problem};
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadHalf, WriteHalf};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
#[expect(
    clippy::disallowed_types,
    reason = "the engine wants one, and a task on the Lifetime waits for it"
)]
use tokio_util::task::TaskTracker;

use attnd_base::home::home_move::target::FrozenFolder;
use attnd_base::home::home_move_unit::at;
use attnd_macros::methods;
use attnd_state::documents::sync_engine::{
    EngineClock, Fault, FolderStatus, News, Stands, Statuses, SyncEngine,
};

const MARKER: &str = ".attn/notebook-sync";

#[derive(Clone)]
pub struct Panicked {
    /// The line of code, which names nothing of the user.
    pub at: String,
    text: String,
}

/// The first panic since the engine was opened. Others can come from it, and be caught sooner.
static PANICKED: Mutex<Option<Panicked>> = Mutex::new(None);

/// For the hook that stops the daemon at a panic: whether the engine ends instead.
pub fn catches(info: &PanicHookInfo) -> bool {
    let catches = is_catching();
    if catches {
        let at = info
            .location()
            .map(|at| format!("{}:{}", at.file(), at.line()));
        PANICKED.lock().get_or_insert_with(|| Panicked {
            at: at.unwrap_or_default(),
            text: format!("it panicked: {}", panic_message(info.payload())),
        });
    }
    catches
}

pub fn panicked() -> Option<Panicked> {
    PANICKED.lock().clone()
}

pub struct Config {
    /// Holds a table for each folder.
    pub tables: String,
    pub trash: String,
    pub device: String,
    pub report_every: Duration,
    pub folders: BTreeMap<String, FolderSpec>,
    pub peers: Vec<String>,
}

fn go_device(daemon: &str) -> String {
    go_device_id(format!("attn-daemon:{daemon}").as_bytes())
}

/// How a folder was synced before this engine: by the Go engine, with the daemon `home`.
pub struct Before {
    pub home: String,
    /// None at the home itself.
    pub index: Option<String>,
}

/// What the Go engine did before stays out of it: that ends while the engine runs.
pub fn are_the_same(
    some: &BTreeMap<String, FolderSpec>,
    others: &BTreeMap<String, FolderSpec>,
) -> bool {
    let known = |spec: &FolderSpec| (spec.id.clone(), spec.root.clone(), spec.role.clone());
    some.len() == others.len()
        && some
            .iter()
            .zip(others)
            .all(|((id, some), (other, others))| id == other && known(some) == known(others))
}

/// A folder that left and came back has a new epoch, and so a new table on each machine.
pub fn table_id(id: &str, epoch: &str) -> String {
    format!("{id}-{epoch}")
}

pub fn folder(
    id: &str,
    epoch: &str,
    root: &str,
    home: Option<&str>,
    before: Option<Before>,
    rescan_every: Duration,
) -> FolderSpec {
    FolderSpec {
        id: table_id(id, epoch),
        root: root.into(),
        marker: MARKER.into(),
        ignores: vec![
            IgnoreRule::new(".*.tmp.*", false),
            IgnoreRule::new(".seed-transfer-*", false),
            IgnoreRule::new(".DS_Store", true),
        ],
        rescan_every,
        role: home.map_or(RoleSpec::Home, |home| RoleSpec::OutpostOf(home.into())),
        go: before.map(|before| GoEra {
            index: before.index.map(|dir| GoIndex {
                dir: dir.into(),
                folder: id.into(),
                home_device: go_device(&before.home),
            }),
            home: before.home,
        }),
    }
}

struct Stream<S>(S);

impl<S: AsyncRead + AsyncWrite + Send + 'static> Link for Stream<S> {
    type Read = ReadHalf<S>;
    type Write = WriteHalf<S>;

    fn split(self) -> (ReadHalf<S>, WriteHalf<S>) {
        tokio::io::split(self.0)
    }
}

fn in_words(problems: &[Problem]) -> String {
    let Some(first) = problems.first() else {
        return String::new();
    };
    let said = match &first.path {
        Some(path) => format!("{}: {}", path.as_str(), first.what),
        None => first.what.clone(),
    };
    match problems.len() {
        1 => said,
        all => format!("{said}, and {} more", all - 1),
    }
}

/// Its text can name a file, so it stays on this machine.
pub const INDEX_UNREAD: &str = "index-unread";

fn found_by_audit(audit: &AuditError) -> Fault {
    match &audit.what {
        AuditFound::Differs => Fault {
            kind: "differs",
            what: "an audit found that two machines had nothing left to sync and did not have the same"
                .into(),
        },
        AuditFound::Unnoticed { count, .. } => Fault {
            kind: "unnoticed",
            what: format!("an audit found changes that the system had not told of: {count}"),
        },
    }
}

fn status_of(folder: FolderState) -> FolderStatus {
    let differs = folder
        .audits
        .iter()
        .any(|audit| audit.what == AuditFound::Differs);
    let error = match folder.errors.is_empty() && differs {
        true => "the two copies are not the same, although both machines have nothing left to sync"
            .into(),
        false => in_words(&folder.errors),
    };
    let stands = match folder.state {
        SyncState::Opening => Stands::Opening,
        SyncState::Away => Stands::Away,
        SyncState::Syncing { left } => Stands::Syncing {
            left: left.try_into().unwrap_or(i64::MAX),
        },
        SyncState::InSync => Stands::InSync,
    };
    let mut faults: Vec<Fault> = folder.audits.iter().map(found_by_audit).collect();
    if let Some(why) = folder.go_index_unread {
        faults.push(Fault {
            kind: INDEX_UNREAD,
            what: format!("the index of the Go engine could not be read: {why}"),
        });
    }
    FolderStatus {
        stands,
        error,
        faults,
    }
}

impl Config {
    fn of_engine(&self) -> Result<EngineConfig, String> {
        let tag: String = go_device(&self.device).chars().take(7).collect();
        Ok(EngineConfig {
            data_dir: self.tables.clone().into(),
            trash_dir: self.trash.clone().into(),
            machine: MachineTag::parse(&tag).map_err(|err| format!("{err:?}"))?,
            random: Random::system(),
        })
    }

    /// Work with the table of a folder that no engine has open. Nothing has it open afterwards either.
    async fn with_closed<T>(
        &self,
        spec: &FolderSpec,
        work: impl AsyncFnOnce(ClosedFolder<'_, RealDisk>) -> Result<T, MoveError>,
    ) -> Result<Result<T, MoveError>, String> {
        #[expect(clippy::disallowed_types, reason = "it is waited for right here")]
        let tracker = TaskTracker::new();
        let (cfg, disk) = (self.of_engine()?, RealDisk::new());
        let ctx = CancellationToken::new();
        let works = catch_in(async {
            let closed = ClosedFolder {
                cfg: &cfg,
                spec,
                disk: &disk,
                tracker: &tracker,
                ctx: &ctx,
            };
            work(closed).await
        });
        let done = works.await;
        ctx.cancel();
        tracker.close();
        tracker.wait().await;
        done.map_err(|panic| format!("it panicked: {}", panic_message(&*panic)))
    }

    /// Gives each table the role that this machine has. A move of the home that ended early can have left it another one.
    async fn settle_roles(&self) -> Result<(), String> {
        for spec in self.folders.values() {
            let is_home = spec.role == RoleSpec::Home;
            let settle = async |closed: ClosedFolder<'_, RealDisk>| match is_home {
                true => closed.resume_home().await,
                false => closed.give_back().await,
            };
            // The last home is refused, and rightly stays frozen until it meets the next one. Whatever else is wrong with
            // the table, the engine finds and tells too, for this folder alone.
            let _ = self.with_closed(spec, settle).await?;
        }
        Ok(())
    }

    /// Makes this machine the home of the folder.
    pub async fn take_over(&self, frozen: &FrozenFolder) -> Result<(), String> {
        let spec = self.folders.values().find(|spec| spec.id == frozen.id);
        let spec = spec.ok_or_else(|| format!("this machine does not sync {}", frozen.id))?;
        let from_last = Frozen::from_bytes(&frozen.frozen)?;
        let taken = self.with_closed(spec, async |closed| closed.take_over(from_last).await);
        let taken = taken.await?;
        taken.map_err(|err| format!("{}: {err}", spec.root.display()))
    }
}

#[methods]
impl SyncEngine {
    /// Opens the folders. Nothing of the engine runs any more once the engine is `gone`.
    pub async fn open(life: &Lifetime, config: Config) -> Result<Option<Arc<SyncEngine>>, String> {
        let tables = config.tables.clone();
        files::run(move |fs| {
            fs.create_dir_all(&tables, 0o700)
                .map_err(at("mkdir", &tables))
        })
        .await?;
        let engine_config = config.of_engine()?;
        PANICKED.lock().take();
        config.settle_roles().await?;
        let (ctx, ends) = life.ctx().without_cancel().with_cancel();
        #[expect(
            clippy::disallowed_types,
            reason = "a task on the Lifetime waits for it"
        )]
        let tracker = TaskTracker::new();
        let stops = CancellationToken::new();
        let folders = config.folders.values().cloned().collect();
        let disk = RealDisk::new();
        let opens = async {
            Engine::open(
                &engine_config,
                folders,
                &disk,
                EngineClock,
                &tracker,
                &stops,
            )
        };
        let opened = catch_in(opens).await;
        let engine = opened.map_err(|panic| format!("it panicked: {}", panic_message(&*panic)))?;
        let gone = CancellationToken::new();
        let engine = Arc::new(SyncEngine {
            engine,
            folders: config.folders,
            peers: Mutex::new(config.peers),
            stops,
            look_again: Notify::new(),
            failed: OnceLock::new(),
            news: Mutex::new(News::default()),
            has_news: Notify::new(),
            is_stopped: AtomicBool::new(false),
            ctx,
            gone: gone.clone(),
        });
        let runs = run(engine.clone(), tracker, ends, gone, config.report_every);
        if let Err(runs) = life.go_or_hand_back("attnsync", runs) {
            engine.ctx.cancel();
            runs.await;
            return Ok(None);
        }
        Ok(Some(engine))
    }

    /// Counts for the streams that these peers open from now on.
    pub fn set_peers(&self, peers: &[String]) {
        peers.clone_into(&mut self.peers.lock());
        self.look_again.notify_one();
    }

    /// Ends this machine's role as the home of the folder, once `next` has all that is in it. Why not, otherwise.
    pub async fn freeze_folder(
        &self,
        spec: &FolderSpec,
        next: &str,
        stops: &CancellationToken,
    ) -> Result<FrozenFolder, String> {
        let freezes = async { self.engine.freeze(&spec.id, next, stops).await };
        let frozen = self.call(freezes).await?;
        let why = match frozen.ok_or("the engine does not have it")? {
            Ok(frozen) => {
                return Ok(FrozenFolder {
                    id: spec.id.clone(),
                    frozen: frozen.to_bytes(),
                });
            }
            Err(FreezeRefused::Trouble(problems)) => in_words(&problems),
            Err(FreezeRefused::Unknown(why)) => why,
            Err(FreezeRefused::Cancelled) => match self.engine.status(&spec.id, next) {
                Some(FolderState {
                    state: SyncState::Syncing { left },
                    ..
                }) if left > 0 => format!("{left} items left"),
                Some(FolderState {
                    state: SyncState::Away,
                    ..
                }) => "it is not connected".into(),
                _ => "it has not said so yet".into(),
            },
        };
        Err(self.panic().unwrap_or(why))
    }

    /// Work of the engine that the daemon waits for. A panic in it ends the engine, and is an error like any other here.
    async fn call<T>(&self, work: impl Future<Output = T>) -> Result<T, String> {
        catch_in(work).await.map_err(|panic| {
            let why = self.panicked(&*panic);
            self.ctx.cancel();
            why
        })
    }

    /// Syncs with a peer over the stream until one of them ends.
    pub async fn serve(
        &self,
        ctx: &CancelCtx,
        peer: &str,
        stream: impl AsyncRead + AsyncWrite + Send + 'static,
    ) -> Result<(), String> {
        let serves = async { self.engine.serve(peer, Stream(stream), &self.stops).await };
        let ended = ctx.wait(self.call(serves)).await;
        match ended.map_err(|err| err.to_string())?? {
            Ended::Cancelled => Ok(()),
            ended => Err(ended.to_string()),
        }
    }

    fn panicked(&self, panic: &(dyn Any + Send)) -> String {
        let why = format!("it panicked: {}", panic_message(panic));
        self.failed.get_or_init(|| why).clone()
    }

    /// The panic that ends the engine.
    pub fn panic(&self) -> Option<String> {
        let caught = self
            .engine
            .failed()
            .or_else(|| self.failed.get().cloned())?;
        Some(panicked().map_or(caught, |first| first.text))
    }

    /// The panic, unless the engine was told to stop before it ended.
    pub fn failure(&self) -> Option<String> {
        self.panic()
            .filter(|_| !self.is_stopped.load(Ordering::SeqCst))
    }

    /// How everything stands now, and which conflict copies came or went since `copies`.
    async fn look(&self, copies: &mut BTreeMap<String, BTreeSet<String>>) -> News {
        let peers = self.peers.lock().clone();
        let mut news = News::default();
        let mut statuses = Statuses::new();
        for (id, spec) in &self.folders {
            for peer in &peers {
                if let Some(state) = self.engine.status(&spec.id, peer) {
                    statuses.insert((id.clone(), peer.clone()), status_of(state));
                }
            }
        }
        news.status = Some(statuses);
        for (id, spec) in &self.folders {
            let Some(Ok(found)) = self.engine.conflicts(&spec.id).await else {
                continue;
            };
            let found: BTreeSet<String> = found
                .into_iter()
                .map(|copy| copy.path.as_str().to_owned())
                .collect();
            let before = copies.entry(id.clone()).or_default();
            let changed: BTreeSet<String> = found.symmetric_difference(before).cloned().collect();
            if !changed.is_empty() {
                news.conflicts.insert(id.clone(), changed);
            }
            *before = found;
        }
        news
    }

    /// Adds to what nobody has heard yet.
    fn take_news(&self, more: News) {
        {
            let mut news = self.news.lock();
            news.status = more.status;
            for (folder, paths) in more.conflicts {
                news.conflicts.entry(folder).or_default().extend(paths);
            }
        }
        self.has_news.notify_one();
    }

    /// Waits for news. None once the engine has ended.
    pub async fn news(&self) -> Option<News> {
        self.ctx.wait(self.has_news.notified()).await.ok()?;
        Some(std::mem::take(&mut self.news.lock()))
    }

    pub fn ctx(&self) -> &CancelCtx {
        &self.ctx
    }

    /// Has the engine end, and returns once nothing of it runs any more.
    pub async fn stop(&self) {
        if !self.gone.is_cancelled() {
            self.is_stopped.store(true, Ordering::SeqCst);
            self.ctx.cancel();
        }
        self.gone().await;
    }

    /// Returns once nothing of the engine runs any more.
    pub async fn gone(&self) {
        self.gone.cancelled().await;
    }
}

#[expect(
    clippy::disallowed_types,
    reason = "this is the task on the Lifetime that waits for it"
)]
async fn run(
    engine: Arc<SyncEngine>,
    tracker: TaskTracker,
    ends: CancelGuard,
    gone: CancellationToken,
    every: Duration,
) {
    let mut events = engine.engine.events();
    let mut copies = BTreeMap::new();
    let looks = async {
        loop {
            events.borrow_and_update();
            if engine.panic().is_some() {
                return;
            }
            let Ok(news) = engine.call(engine.look(&mut copies)).await else {
                return;
            };
            engine.take_news(news);
            #[expect(
                clippy::disallowed_methods,
                reason = "it paces a look at work on real disks"
            )]
            tokio::time::sleep(every).await;
            tokio::select! {
                _ = events.changed() => {}
                () = engine.look_again.notified() => {}
            }
        }
    };
    let _ = engine.ctx.wait(looks).await;
    ends.cancel();
    engine.stops.cancel();
    tracker.close();
    tracker.wait().await;
    gone.cancel();
}
