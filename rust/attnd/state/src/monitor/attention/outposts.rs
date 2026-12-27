use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::machines::bridge_session::BridgeSession;

/// The links that were looked at, each once, and the machines whose sessions were taken up since the home started.
#[derive(Default)]
pub struct Outposts {
    pub started: HashSet<String>,
    pub checking: HashMap<String, Arc<BridgeSession>>,
}
