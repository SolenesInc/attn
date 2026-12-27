use std::collections::HashSet;
use std::sync::Arc;

use attn_store::DelegationChanges;
use parking_lot::Mutex;

/// The operations that run now, and who waits for a change of one.
#[derive(Default)]
pub struct Operations {
    pub running: Arc<Mutex<HashSet<String>>>,
    pub changes: DelegationChanges,
}
