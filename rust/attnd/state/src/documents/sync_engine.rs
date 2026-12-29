use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::os::fd::OwnedFd;
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use attn_foundation::faultpoint;
use attn_rt::CancelCtx;
use attnsync_clock::{Clock, Instant, RealClock};
use attnsync_disk::RealDisk;
use attnsync_engine::{Engine, FolderSpec};
use parking_lot::Mutex;
use serde::Deserialize;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FolderStatus {
    pub scan_complete: bool,
    pub local_sequence: i64,
    pub peer_sequence: i64,
    pub need_items: i64,
    pub need_deletes: i64,
    pub need_bytes: i64,
    pub error: String,
    /// Said by an engine that needs no counters to say it.
    #[serde(skip)]
    pub stands: Option<Stands>,
    #[serde(skip)]
    pub faults: Vec<Fault>,
}

/// Something that the engine should not have let happen. It says nothing of what the folder holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub kind: &'static str,
    pub what: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// The folder is read for the first time.
    Opening,
    Away,
    Syncing {
        left: i64,
    },
    InSync,
}

/// How each folder and peer stand.
pub type Statuses = HashMap<(String, String), FolderStatus>;

/// What changed since the news were last taken.
#[derive(Default)]
pub struct News {
    /// Holds only once the conflicts beside it are counted.
    pub status: Option<Statuses>,
    /// The conflict copies that came or went, for each folder.
    pub conflicts: BTreeMap<String, BTreeSet<String>>,
    /// The engine reported more than it could keep, so any conflict copy may have come or gone.
    pub missed: bool,
}

pub struct Outgoing {
    pub line: Vec<u8>,
    pub hands_over: Option<Arc<OwnedFd>>,
}

#[derive(Default)]
pub struct Waiting {
    pub last: u64,
    /// Whoever waits for the answer to a request or for the end of a stream.
    pub answers: HashMap<u64, oneshot::Sender<String>>,
    pub ended: Option<String>,
    pub is_stopped: bool,
}

#[derive(Default)]
pub struct Known {
    pub waiting: Mutex<Waiting>,
    pub news: Mutex<News>,
    pub has_news: Notify,
}

/// The time of the attnsync engine. A test breaks it to have the engine panic.
#[derive(Clone, Copy, Debug)]
pub struct EngineClock;

impl EngineClock {
    fn real(self) -> RealClock {
        assert!(
            !faultpoint::on(faultpoint::NOTEBOOK_ENGINE_CLOCK),
            "the clock of the Notebook engine is broken"
        );
        RealClock
    }
}

impl Clock for EngineClock {
    fn now(&self) -> SystemTime {
        self.real().now()
    }

    fn instant(&self) -> Instant {
        self.real().instant()
    }

    fn sleep_until(&self, deadline: Instant) -> impl Future<Output = ()> + Send {
        let clock = self.real();
        async move { clock.sleep_until(deadline).await }
    }
}

/// The engine that runs inside the daemon.
pub struct Attnsync {
    pub engine: Engine<RealDisk, EngineClock>,
    /// By the id that the home and its outposts know the folder by. The engine works with these until it ends.
    pub folders: BTreeMap<String, FolderSpec>,
    pub peers: Mutex<Vec<String>>,
    /// Ends the tasks of the engine.
    pub stops: CancellationToken,
    /// Has the news told again although nothing happened in the engine.
    pub look_again: Notify,
    /// The panic of a call into the engine. The engine ends with it, as it does with one of its own tasks.
    pub failed: OnceLock<String>,
}

pub enum Runs {
    Program(mpsc::UnboundedSender<Outgoing>),
    Attnsync(Attnsync),
}

/// The engine, for as long as it runs.
pub struct SyncEngine {
    pub known: Arc<Known>,
    pub runs: Runs,
    /// Ends when the engine is told to stop, or ends by itself.
    pub ctx: CancelCtx,
    /// Ends once nothing of the engine runs any more.
    pub gone: CancellationToken,
}
