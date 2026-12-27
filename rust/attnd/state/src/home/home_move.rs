use std::sync::{Arc, OnceLock};

use attn_protocol::HomeMove;
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

/// What the daemon keeps of a move of its home.
#[derive(Default)]
pub struct HomeMoves {
    pub running: Mutex<Running>,
    /// Held while this machine stages, commits or forgets a home that moves to it. Nobody waits for it.
    pub target: tokio::sync::Mutex<()>,
}

#[derive(Default)]
pub struct Running {
    pub in_flight: bool,
    pub checking: Option<HomeMove>,
    pub run: Option<Arc<Run>>,
    /// Stops the wait for the home's agents, while there is one.
    pub wrap_up: Option<CancellationToken>,
}

pub struct Run {
    pub id: String,
    pub ended: CancellationToken,
    pub outcome: OnceLock<Result<HomeMove, String>>,
}
