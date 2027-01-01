use std::collections::HashMap;

use parking_lot::Mutex;
use tokio::sync::Notify;

#[derive(Default)]
pub struct AgentLimits {
    pub changed: Notify,
    /// The limits that hold, by the root process of the agent or of the server.
    pub limited: Mutex<HashMap<i32, Limited>>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Limited {
    pub limit: u64,
    /// Whether the user gave an agent there a limit of its own.
    pub is_own: bool,
}
