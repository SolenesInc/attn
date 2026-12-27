use std::collections::HashMap;

use attn_protocol::SessionID;
use attn_rt::clock::FuncTimer;

/// How far the ends of the runs in each routine chat are settled, and when a bot that could take no result is asked again.
#[derive(Default)]
pub struct RoutineHandoffs {
    pub settled: HashMap<SessionID, i64>,
    pub retries: HashMap<String, FuncTimer>,
}
