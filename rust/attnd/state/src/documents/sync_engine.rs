use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::os::fd::OwnedFd;
use std::sync::Arc;

use attn_rt::CancelCtx;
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

/// The engine, for as long as its program runs.
pub struct SyncEngine {
    pub known: Arc<Known>,
    pub requests: mpsc::UnboundedSender<Outgoing>,
    /// Ends when the engine is told to stop, or ends by itself.
    pub ctx: CancelCtx,
    /// Ends once the program is gone.
    pub gone: CancellationToken,
}
