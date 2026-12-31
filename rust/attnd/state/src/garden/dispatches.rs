use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_protocol::SessionID;

/// What the dispatch records say of the sessions they are about.
#[derive(Debug, Clone, Default)]
pub struct DispatchRecords {
    pub crowns: HashMap<SessionID, String>,
    pub dispatchers: HashMap<SessionID, Actor>,
    pub from_chief: HashSet<SessionID>,
}

/// Who is above each session: who delegated to it, or the session that started its conversation in a harness's server.
#[derive(Debug, Clone, Default)]
pub struct Dispatches {
    pub records: Arc<DispatchRecords>,
    pub started_by: Arc<HashMap<SessionID, SessionID>>,
}
