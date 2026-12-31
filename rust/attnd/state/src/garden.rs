pub mod body;
pub mod dispatches;
pub mod push;
pub mod seeds;

use std::sync::Arc;

use attn_rt::docstore::DocumentsMemo;

/// What the daemon keeps of its garden between commands.
#[derive(Default)]
pub struct Garden {
    pub seeds: DocumentsMemo<Arc<seeds::GardenSeeds>>,
    pub beds: DocumentsMemo<Arc<seeds::GardenBeds>>,
    /// Locked over reads and commits of the store.
    pub roles: tokio::sync::Mutex<i64>,
    /// Locked over the check that a bed is new or unchanged and the write that follows.
    pub bed_changes: tokio::sync::Mutex<()>,
    /// Locked from the check that a plot does not use a check id to the write that uses it.
    pub check_ids: tokio::sync::Mutex<()>,
    pub dispatches: DocumentsMemo<Arc<dispatches::DispatchRecords>>,
    pub inline_edits: body::InlineEdits,
    /// The seeds that wait on a pull request of no session, each reported once.
    pub untracked_harvests: parking_lot::Mutex<std::collections::HashSet<String>>,
    /// Held while the files of a seed move, and until the garden knows of it.
    pub files: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// Whether the next send to the clients has to look for seeds that changed.
    pub seeds_changed: std::sync::atomic::AtomicBool,
    /// The seeds that something happened to since the last send to the clients, by profile.
    pub touched:
        parking_lot::Mutex<std::collections::HashMap<String, std::collections::BTreeSet<String>>>,
}
