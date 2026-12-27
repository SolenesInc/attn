use std::collections::HashMap;

use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// How the script answered what the person did in its surface.
#[derive(Debug)]
pub struct CallOutcome {
    pub outcome: &'static str,
    pub reason: String,
}

/// The script's side of the connection. One task writes, so a script that stops reading holds nobody else.
pub struct SurfaceStream {
    pub out: mpsc::Sender<String>,
    pub state: Mutex<StreamState>,
    /// The writer writes the farewell and ends.
    pub closing: CancellationToken,
    /// The writer writes what is queued and ends.
    pub draining: CancellationToken,
    /// The connection is gone, also in the middle of a write.
    pub cut: CancellationToken,
    pub written: CancellationToken,
}

#[derive(Default)]
pub struct StreamState {
    pub closed: bool,
    pub farewell: Option<String>,
    pub calls: HashMap<String, oneshot::Sender<CallOutcome>>,
}
