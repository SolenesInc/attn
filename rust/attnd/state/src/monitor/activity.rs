use std::collections::HashMap;
use std::time::SystemTime;

use attn_protocol::SessionID;
use parking_lot::Mutex;

/// When each session was last looked at and paid for, and what went wrong, since the daemon started.
#[derive(Default)]
pub struct ActivityRuns(pub Mutex<HashMap<SessionID, Run>>);

#[derive(Clone, Default)]
pub struct Run {
    pub observed_at: Option<SystemTime>,
    pub spent_at: Option<SystemTime>,
    pub error: String,
}
