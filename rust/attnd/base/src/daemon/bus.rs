use attnd_macros::methods;
use attnd_state::daemon::Daemon;

use crate::daemon::facts::SESSION_MESSAGE_ADDED;

/// Events that carry text, which stays in the log only until every listener has it.
pub const LEAVES_ONCE_READ: &[&str] = &[SESSION_MESSAGE_ADDED];

pub const COMPACTABLE: &[&str] = &[
    "session.title.changed",
    "document.changed",
    "document.collection.removed",
    "document.collection.redeclared",
    "session.assistant_window.changed",
];

#[methods]
impl Daemon {
    /// Tells of facts that a store write committed with its own change.
    pub async fn announce_committed(&self) {
        self.snapshots.coalesce(self.bus.announce()).await;
    }
}
