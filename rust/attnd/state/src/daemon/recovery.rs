use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::SystemTime;

use tokio_util::sync::CancellationToken;

use crate::daemon::websocket::WsClient;

/// The sessions that recovery may change, and when it began. What a client opens or changes after that is not its to settle.
pub struct PreviousRun {
    pub sessions: BTreeSet<String>,
    pub recovery_began: SystemTime,
}

pub struct Recovery {
    pub recovering: bool,
    pub terminals_found: bool,
    pub terminals_ready: CancellationToken,
    pub waiting: Vec<Arc<WsClient>>,
    pub previous: Option<Arc<PreviousRun>>,
    pub began: SystemTime,
    pub settled: CancellationToken,
}
