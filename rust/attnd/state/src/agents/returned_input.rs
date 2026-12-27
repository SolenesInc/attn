use std::collections::{HashMap, HashSet, VecDeque};

use attn_protocol::SessionID;
use attn_session_monitor::Delivery;
use parking_lot::Mutex;

#[derive(Default)]
pub struct ReturnedInputs(pub Mutex<Returned>);

#[derive(Default)]
pub struct Returned {
    pub queued: HashMap<SessionID, VecDeque<Delivery>>,
    pub placing: HashSet<SessionID>,
    /// Those that were asked for again while they were being placed.
    pub again: HashSet<SessionID>,
}
