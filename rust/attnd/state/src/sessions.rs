pub mod app_server_host;
pub mod fork_offer;
pub mod harnesses;
pub mod launch_watch;
pub mod server_adopt;
pub mod session_cost;

use std::sync::Arc;

use attn_session_monitor::session_lifecycle::SessionLifecycles;

use crate::sessions::app_server_host::Registered;
use crate::sessions::fork_offer::ForkOffers;
use crate::sessions::harnesses::Harnesses;
use crate::sessions::launch_watch::LaunchWatches;
use crate::sessions::server_adopt::PendingAdoptions;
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
    pub pending_adoptions: PendingAdoptions,
}
