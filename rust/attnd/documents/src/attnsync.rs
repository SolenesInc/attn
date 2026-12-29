//! The attnsync engine, which runs inside the daemon. Every call into it goes through `SyncEngine::call`, so that a panic of
//! the engine ends the engine and not the daemon.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::PanicHookInfo;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_rt::{CancelCtx, CancelGuard, Lifetime, files};
use attnsync_clock::Random;
use attnsync_disk::{IgnoreRule, RealDisk};
use attnsync_engine::{
    AuditError, AuditFound, Engine, FolderSpec, FolderState, GoEra, GoIndex, RoleSpec, SyncState,
    catch_in, go_device_id, is_catching, panic_message,
};
use attnsync_kernel::MachineTag;
use attnsync_link::{Ended, Link, Problem};
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadHalf, WriteHalf};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
#[allow(
    clippy::disallowed_types,
    reason = "the engine wants one, and a task on the Lifetime waits for it"
)]
use tokio_util::task::TaskTracker;

use crate::prelude::*;
use attnd_base::home::home_move_unit::at;
use attnd_macros::methods;
use attnd_state::documents::sync_engine::{
    Attnsync, EngineClock, Fault, FolderStatus, Known, News, Runs, Stands, SyncEngine,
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
        scan_complete: stands != Stands::Opening,
        error,
        stands: Some(stands),
        faults,
        ..FolderStatus::default()
    }
}

#[methods]
impl Attnsync {
    fn panicked(&self, panic: &(dyn Any + Send)) -> String {
        let why = format!("it panicked: {}", panic_message(panic));
        self.failed.get_or_init(|| why).clone()
    }

    /// Why the engine ended by itself.
    fn failure(&self) -> Option<String> {
        let caught = self
            .engine
            .failed()
            .or_else(|| self.failed.get().cloned())?;
        Some(panicked().map_or(caught, |first| first.text))
    }

    /// How everything stands now, and which conflict copies came or went since `copies`.
    async fn look(&self, copies: &mut BTreeMap<String, BTreeSet<String>>) -> News {
        let peers = self.peers.lock().clone();
        let mut news = News::default();
        let mut statuses = attnd_state::documents::sync_engine::Statuses::new();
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
}

#[methods]
impl SyncEngine {
    /// Opens the folders. Nothing of the engine runs any more once the engine is `gone`.
    pub async fn open_attnsync(
        life: &Lifetime,
        config: Config,
    ) -> Result<Option<Arc<SyncEngine>>, String> {
        let tables = config.tables.clone();
        files::run(move |fs| {
            fs.create_dir_all(&tables, 0o700)
                .map_err(at("mkdir", &tables))
        })
        .await?;
        let tag: String = go_device(&config.device).chars().take(7).collect();
        let engine_config = attnsync_engine::EngineConfig {
            data_dir: config.tables.into(),
            trash_dir: config.trash.into(),
            machine: MachineTag::parse(&tag).map_err(|err| format!("{err:?}"))?,
            random: Random::system(),
        };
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
        PANICKED.lock().take();
        let opened = catch_in(opens).await;
        let engine = opened.map_err(|panic| format!("it panicked: {}", panic_message(&*panic)))?;
        let gone = CancellationToken::new();
        let engine = Arc::new(SyncEngine {
            known: Arc::new(Known::default()),
            runs: Runs::Attnsync(Attnsync {
                engine,
                folders: config.folders,
                peers: Mutex::new(config.peers),
                stops,
                look_again: Notify::new(),
                failed: OnceLock::new(),
            }),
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
        if let Runs::Attnsync(of) = &self.runs {
            peers.clone_into(&mut of.peers.lock());
            of.look_again.notify_one();
        }
    }

    /// Work of the engine that the daemon waits for. A panic in it ends the engine, and is an error like any other here.
    pub async fn call<T>(&self, of: &Attnsync, work: impl Future<Output = T>) -> Result<T, String> {
        catch_in(work).await.map_err(|panic| {
            let why = of.panicked(&*panic);
            self.ctx.cancel();
            why
        })
    }

    pub async fn serve_attnsync(
        &self,
        of: &Attnsync,
        ctx: &CancelCtx,
        peer: &str,
        stream: impl AsyncRead + AsyncWrite + Send + 'static,
    ) -> Result<(), String> {
        let serves = async { of.engine.serve(peer, Stream(stream), &of.stops).await };
        let ended = ctx.wait(self.call(of, serves)).await;
        match ended.map_err(|err| err.to_string())?? {
            Ended::Cancelled => Ok(()),
            ended => Err(ended.to_string()),
        }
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
    let Runs::Attnsync(of) = &engine.runs else {
        return;
    };
    let mut events = of.engine.events();
    let mut copies = BTreeMap::new();
    let looks = async {
        loop {
            events.borrow_and_update();
            if of.failure().is_some() {
                return;
            }
            let Ok(news) = engine.call(of, of.look(&mut copies)).await else {
                return;
            };
            engine.known.take_news(news);
            #[expect(
                clippy::disallowed_methods,
                reason = "it paces a look at work on real disks"
            )]
            tokio::time::sleep(every).await;
            tokio::select! {
                _ = events.changed() => {}
                () = of.look_again.notified() => {}
            }
        }
    };
    let _ = engine.ctx.wait(looks).await;
    ends.cancel();
    of.stops.cancel();
    tracker.close();
    tracker.wait().await;
    engine.known.end(of.failure().unwrap_or_default());
    gone.cancel();
}
