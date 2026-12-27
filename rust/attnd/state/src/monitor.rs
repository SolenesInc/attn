pub mod activity;
pub mod attention;
pub mod index;
pub mod model_calls;
pub mod presence;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use parking_lot::Mutex;

use crate::monitor::attention::ledger;
use crate::monitor::model_calls::{sender, spare};

#[derive(Default)]
pub struct Monitors {
    pub index: Arc<index::Index>,
    pub terminals_dirty: AtomicBool,
    pub attention: ledger::Ledger,
    pub activity: activity::ActivityRuns,
    pub running: sender::Running,
    pub spare: spare::SpareSlot,
    pub departed_present_until: Mutex<Option<SystemTime>>,
}
