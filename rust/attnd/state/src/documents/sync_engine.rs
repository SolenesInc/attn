use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use attn_foundation::faultpoint;
use attn_rt::CancelCtx;
use attnsync_clock::{Clock, Instant, RealClock};
use attnsync_disk::RealDisk;
use attnsync_engine::{Engine, FolderSpec};
use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderStatus {
    pub stands: Stands,
    pub error: String,
    pub faults: Vec<Fault>,
}

/// Something that the engine should not have let happen. It says nothing of what the folder holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub kind: &'static str,
    pub what: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stands {
    /// The folder is read for the first time.
    #[default]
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

/// The attnsync engine, which runs inside the daemon until it is told to stop or panics.
pub struct SyncEngine {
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
    pub news: Mutex<News>,
    pub has_news: Notify,
    pub is_stopped: AtomicBool,
    /// Ends when the engine is told to stop, or ends by itself.
    pub ctx: CancelCtx,
    /// Ends once nothing of the engine runs any more.
    pub gone: CancellationToken,
}
