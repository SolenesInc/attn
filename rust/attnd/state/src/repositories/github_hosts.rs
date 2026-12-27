use attn_git::github::ClientRegistry;
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::repositories::pr_details::{LaunchFetch, PrDetailFetches};

/// What the daemon keeps of GitHub while it runs.
#[derive(Default)]
pub struct GitHub {
    pub clients: ClientRegistry,
    /// Cancelled once the version of `gh` is known at the start.
    pub cli_checked: CancellationToken,
    /// Cancelled once the hosts were looked for the first time.
    pub hosts_known: CancellationToken,
    pub off_logged: Mutex<bool>,
    /// One read of every host's pull requests at a time, until what it found is stored.
    pub refreshing: tokio::sync::Mutex<()>,
    pub detail_fetches: PrDetailFetches,
    pub launch_fetch: LaunchFetch,
}
