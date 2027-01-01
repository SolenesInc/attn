pub mod app_server_host;
pub mod fork_offer;
pub mod harnesses;
pub mod launch_watch;
pub mod server_start;
pub mod session_cost;

use std::collections::HashMap;
use std::sync::Arc;

use attn_session_monitor::queue_order::{Placed, QueueWalk};
use attn_session_monitor::session_lifecycle::SessionLifecycles;

use crate::sessions::app_server_host::Registered;
use crate::sessions::fork_offer::ForkOffers;
use crate::sessions::harnesses::Harnesses;
use crate::sessions::launch_watch::LaunchWatches;
use crate::sessions::server_start::PendingStarts;
use crate::sessions::session_cost::CostWindows;

pub struct Sessions {
    pub lifecycles: Arc<SessionLifecycles>,
    pub harnesses: Harnesses,
    pub registered: Arc<Registered>,
    pub launch_watches: LaunchWatches,
    pub fork_offers: ForkOffers,
    /// Held while files that are gone are forgotten.
    pub forgetting_files: tokio::sync::Mutex<()>,
    pub cost_windows: CostWindows,
    pub pending_starts: PendingStarts,
    /// By profile. Held while an order is worked out, so that revisions grow in the order of what was read.
    pub queues: tokio::sync::Mutex<HashMap<String, Queue>>,
}

#[derive(Default)]
pub struct Queue {
    pub walk: QueueWalk,
    pub placed: Vec<Placed>,
    /// 0 until the order is first worked out.
    pub revision: i64,
}
