use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

/// What a refresh remembers of the ones before it. A restart forgets it, and with it the delay before an outage is told.
#[derive(Default)]
pub struct RefreshMemory {
    pub seen: tokio::sync::Mutex<Seen>,
    /// The home left this machine. The refresh that is running may still write what it saw, so the next one forgets.
    pub home_left: AtomicBool,
}

#[derive(Default)]
pub struct Seen {
    pub failing_since: HashMap<String, SystemTime>,
    pub not_found_since: HashMap<String, SystemTime>,
}
