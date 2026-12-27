use std::collections::{HashMap, HashSet};

use attn_foundation::who::Actor;
use attn_protocol::SessionID;

/// What the dispatch records say of the sessions they are about.
#[derive(Debug, Clone, Default)]
pub struct Dispatches {
    pub crowns: HashMap<SessionID, String>,
    pub dispatchers: HashMap<SessionID, Actor>,
    pub from_chief: HashSet<SessionID>,
}
