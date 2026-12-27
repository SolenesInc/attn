use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use attn_links::bridge::CourierHold;
use parking_lot::Mutex;

pub struct Held {
    pub route: Arc<dyn CourierHold>,
    /// Set by the courier when it ends. The courier holds its locks then, so nothing of it may be dropped at that moment.
    pub ended: Arc<AtomicBool>,
    pub profile: String,
    pub session: String,
}

/// The couriers of one viewer, by the names it gave them. None once the viewer has gone.
pub struct ChatWatches(pub Mutex<Option<HashMap<String, Held>>>);

impl Default for ChatWatches {
    fn default() -> Self {
        ChatWatches(Mutex::new(Some(HashMap::new())))
    }
}
