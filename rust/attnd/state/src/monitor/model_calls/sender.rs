use std::sync::Arc;

use tokio::sync::Semaphore;

// Each running call holds a harness process of 200 to 300 MB; healthy use is one dictation at a time, and six ran in
// parallel in the probes (plot s-jhntry, D6).
pub const RUNNING_TRIPWIRE: usize = 8;

/// The model calls that people and senders asked for and that run now.
pub struct Running(pub Arc<Semaphore>);

impl Default for Running {
    fn default() -> Running {
        Running(Arc::new(Semaphore::new(RUNNING_TRIPWIRE)))
    }
}
