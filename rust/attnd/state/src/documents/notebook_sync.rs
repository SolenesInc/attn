pub mod state;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_protocol::{NotebookSyncFolder, OutpostNotebook};
use attn_rt::clock::FuncTimer;
use parking_lot::Mutex;
use tokio::sync::{Notify, watch};

use crate::documents::notebook_folders::NotebookFolder;
use crate::documents::notebook_sync::state::{NotebookState, Report};
use crate::documents::sync_engine::{Statuses, SyncEngine};
use crate::machines::bridge_session::BridgeSession;

pub type Folders = BTreeMap<String, String>;

pub struct Stream {
    pub id: u64,
    pub error: String,
}

/// The engine as it runs now, and what it and the outposts said.
pub struct Run {
    pub engine: Arc<SyncEngine>,
    pub refresh: Arc<Notify>,
    pub home: String,
    pub is_home: bool,
    pub peers: Vec<String>,
    /// The folders that sync, by id, and where they are.
    pub folders: Folders,
    /// The folders that cannot sync, and why.
    pub failed: Folders,
    pub streams: HashMap<String, Stream>,
    pub opened: u64,
    pub reports: HashMap<String, Report>,
    pub conflicts: BTreeMap<String, BTreeSet<String>>,
    /// What the engine last said, once the conflicts that came with it are counted.
    pub statuses: Statuses,
}

/// What a move of the home asks of the sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ForMove {
    #[default]
    Nothing,
    /// The home is held, and the engine goes on until the next home has everything.
    GoesOn,
    /// No engine may run: it could meet a machine that is not yet what the move makes of it.
    Closed,
}

#[derive(Default)]
pub struct Known {
    pub state: Option<NotebookState>,
    /// The folders of the home, once they are listed.
    pub folders: Option<Vec<NotebookFolder>>,
    pub run: Option<Run>,
    pub error: String,
    /// The list of folders that each outpost has taken in.
    pub taken: HashMap<String, Vec<NotebookSyncFolder>>,
    /// The outposts that refused the list of folders, and why.
    pub rejections: HashMap<String, String>,
    /// The faults of the engine that this daemon has told of: the folder, and the kind.
    pub told: HashSet<(String, String)>,
    pub for_move: ForMove,
    pub reporting: Weak<BridgeSession>,
    pub home_verdict: OutpostNotebook,
    pub shown: (String, String),
    pub restart: Option<FuncTimer>,
    pub restart_after: Option<Duration>,
}

pub struct NotebookSync {
    /// One change of what the engine syncs at a time.
    pub configuring: tokio::sync::Mutex<()>,
    /// Held from the read of the state to the end of its write, so that no two changes start from the same one.
    pub saving: Arc<tokio::sync::Mutex<()>>,
    pub known: Mutex<Known>,
    pub changed: watch::Sender<()>,
    pub folders_changed: watch::Sender<()>,
}

impl Default for NotebookSync {
    fn default() -> NotebookSync {
        NotebookSync {
            configuring: Default::default(),
            saving: Default::default(),
            known: Default::default(),
            changed: watch::Sender::new(()),
            folders_changed: watch::Sender::new(()),
        }
    }
}
