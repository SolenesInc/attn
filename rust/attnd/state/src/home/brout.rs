use std::sync::{Arc, OnceLock};

use attn_rt::CancelGuard;
use brout::gateway::Gateway;
use brout::server::Server;
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

pub struct Running {
    pub gateway: Arc<Gateway>,
    pub server: Server,
}

/// What the daemon keeps of Brout.
#[derive(Default)]
pub struct Brout {
    pub running: OnceLock<Running>,
    pub load: Mutex<Load>,
    /// Held while the document is read or replaced, also over the keychain's writes.
    pub reloading: tokio::sync::Mutex<()>,
    pub endpoint: Endpoint,
}

#[derive(Default)]
pub struct Load {
    pub read: bool,
    pub loading: bool,
    pub err: Option<String>,
    pub generation: u64,
    /// Ends the load that runs when it is dropped.
    pub cancel: Option<CancelGuard>,
    /// The secrets, when the load has them already.
    pub secrets: Option<Result<String, String>>,
}

#[derive(Default)]
pub struct Endpoint {
    pub configuring: tokio::sync::Mutex<()>,
    pub listening: Mutex<Option<Listening>>,
    pub state: Mutex<String>,
}

pub struct Listening {
    pub address: String,
    pub bound: String,
    pub stop: CancellationToken,
    /// Cancelled once the port is free again.
    pub closed: CancellationToken,
}
