use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::SystemTime;

use attn_protocol::SessionID;

/// What the asks keep in memory.
#[derive(Default)]
pub struct Asks {
    /// Held while the row of an attachment and its files change together.
    pub attachments: tokio::sync::Mutex<()>,
    pub held: tokio::sync::Mutex<HeldAsksRead>,
    /// Counts the facts that may have changed who holds an open ask.
    pub held_changes: AtomicU64,
}

/// Which session takes the answer of each open ask, as it was last read for a client.
#[derive(Default)]
pub struct HeldAsksRead {
    pub asks: Arc<HeldAsks>,
    pub unheld: Arc<Vec<UnheldAsk>>,
    /// The `held_changes` that `asks` takes in. None until the first read.
    pub changes: Option<u64>,
    /// The sessions whose asks a read found changed, and that no app was sent since.
    pub unsent: HashSet<SessionID>,
}

/// The open asks that wait for the user, by the session that takes the answer, oldest first.
pub type HeldAsks = HashMap<SessionID, Vec<HeldAsk>>;

/// An open ask that waits for the user and whose answer no session takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnheldAsk {
    pub profile: String,
    pub ask: HeldAsk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldAsk {
    pub id: String,
    pub since: Option<SystemTime>,
}
