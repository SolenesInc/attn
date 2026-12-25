//! What a phone holds open, and which of it changed since it was last sent.

use std::collections::BTreeSet;

use parking_lot::Mutex;
use tokio::sync::Notify;

#[derive(Default)]
struct Held {
    open: BTreeSet<String>,
    changed: BTreeSet<String>,
}

#[derive(Default)]
pub struct PhoneWatches {
    held: Mutex<Held>,
    pub pending: Notify,
}

impl PhoneWatches {
    pub fn hold(&self, id: &str) {
        self.held.lock().open.insert(id.into());
    }

    pub fn release(&self, id: &str) {
        let mut held = self.held.lock();
        held.open.remove(id);
        held.changed.remove(id);
    }

    pub fn note_changed(&self, id: &str) {
        let mut held = self.held.lock();
        if held.open.contains(id) {
            held.changed.insert(id.into());
            self.pending.notify_one();
        }
    }

    pub fn note_every_changed(&self) {
        let mut held = self.held.lock();
        if !held.open.is_empty() {
            held.changed = held.open.clone();
            self.pending.notify_one();
        }
    }

    pub fn take_changed(&self) -> BTreeSet<String> {
        std::mem::take(&mut self.held.lock().changed)
    }
}
