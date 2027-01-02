use std::collections::HashMap;
use std::sync::Arc;

use attn_machine::machinevitals::ProcessTable;
use parking_lot::Mutex;
use tokio::sync::Notify;

#[derive(Default)]
pub struct AgentLimits {
    pub changed: Notify,
    /// The newest reading of the machine that the limits were not checked against yet.
    pub reading: Mutex<Option<Arc<ProcessTable>>>,
    pub read: Notify,
    /// The limits that hold, by the root process of the agent or of the server.
    pub limited: Mutex<HashMap<i32, Limited>>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Limited {
    pub limit: u64,
    /// Whether the user gave an agent there a limit of its own.
    pub is_own: bool,
}
