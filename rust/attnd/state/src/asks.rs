use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_protocol::SessionID;

/// What the asks keep in memory.
#[derive(Default)]
pub struct Asks {
    /// Held while the row of an attachment and its files change together.
    pub attachments: tokio::sync::Mutex<()>,
    /// Which session takes the answer of each open ask. None until the queue first reads it.
    pub held: tokio::sync::Mutex<Option<Arc<HeldAsks>>>,
}

/// The open asks that wait for the user, by the session that takes the answer, oldest first.
pub type HeldAsks = HashMap<SessionID, Vec<HeldAsk>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldAsk {
    pub id: String,
    pub since: Option<SystemTime>,
}
