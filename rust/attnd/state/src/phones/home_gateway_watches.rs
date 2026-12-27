use std::collections::BTreeSet;

use parking_lot::Mutex;
use tokio::sync::Notify;

#[derive(Default)]
pub struct Held {
    pub open: BTreeSet<String>,
    pub changed: BTreeSet<String>,
}

#[derive(Default)]
pub struct PhoneWatches {
    pub held: Mutex<Held>,
    pub pending: Notify,
}
