use attnd_macros::methods;
use attnd_state::daemon::Daemon;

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
