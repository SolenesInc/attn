use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};

/// A counter that beats whenever the link's traffic or state moves, so a waiter can sleep
/// until something happened instead of polling.
#[derive(Clone, Default)]
pub struct Pulse(Arc<(Mutex<u64>, Condvar)>);

impl Pulse {
    pub fn beat(&self) {
        let (count, moved) = &*self.0;
        *count.lock() += 1;
        moved.notify_all();
    }

    pub fn count(&self) -> u64 {
        *self.0.0.lock()
    }

    /// Blocks until the count passes `seen`. Returns false when `tripwire` ran out first.
    pub fn wait_past(&self, seen: u64, tripwire: Duration) -> bool {
        let (count, moved) = &*self.0;
        let mut count = count.lock();
        moved.wait_while_for(&mut count, |count| *count <= seen, tripwire);
        *count > seen
    }
}
