use std::collections::HashMap;
use std::sync::OnceLock;

use attn_protocol::{MachineClones, RepositoryScan};
use parking_lot::Mutex;

use crate::daemon::shared_call::SharedCalls;

/// The scans of the machines that run, and how the last of each went.
#[derive(Default)]
pub struct RepositoryScans {
    pub running: OnceLock<SharedCalls<String, RepositoryScan>>,
    pub last: Mutex<HashMap<String, MachineClones>>,
}
