use std::collections::HashMap;
use std::time::Duration;

use attn_foundation::command;
use attn_harness::harness::{ClientCommand, CronJob, ProfileSnapshot, SocketCommand};
use parking_lot::Mutex;

/// What the adapters registered while they were built. The daemon serves each under a name of its own.
#[derive(Default)]
pub struct Registered {
    pub client: Mutex<HashMap<String, ClientCommand>>,
    pub socket: Mutex<HashMap<String, SocketCommand>>,
    pub catalog: Mutex<HashMap<String, command::Handler>>,
    pub snapshots: Mutex<Vec<ProfileSnapshot>>,
    pub crons: Mutex<Vec<HarnessCron>>,
}

#[derive(Clone)]
pub struct HarnessCron {
    pub kind: String,
    pub interval: Duration,
    pub run_on_start: bool,
    pub run: CronJob,
}
