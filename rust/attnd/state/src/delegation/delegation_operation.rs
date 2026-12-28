use std::collections::HashSet;
use std::sync::Arc;

use attn_protocol::SessionID;
use attn_store::DelegationChanges;
use parking_lot::Mutex;

/// The operations that run now, and who waits for a change of one.
#[derive(Default)]
pub struct Operations {
    pub running: Arc<Mutex<HashSet<String>>>,
    pub changes: DelegationChanges,
    /// The operations that failed and whose failure is being told. Whoever waits for one hears of it after that.
    pub telling: Mutex<HashSet<String>>,
    /// The workers that the user closed before their first turn. Their bot was told, so it reads of no failure too.
    pub closed_by_user: Mutex<HashSet<SessionID>>,
}
