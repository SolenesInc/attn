mod app;
mod authorization;
mod bed_commands;
mod beds;
mod body;
mod check_moves;
mod checks;
mod chief;
mod commands;
mod continuations;
mod dispatches;
mod edit_commands;
mod error;
mod evidence;
mod executions;
mod file_transfers;
mod harvest_when;
mod links;
mod listing;
pub mod log;
mod notes;
mod paging;
mod parties;
mod patch_ops;
mod places;
mod planting;
mod push;
mod read;
mod resume;
mod roles;
mod scope;
mod search;
mod seed_files;
mod seeds;
mod serving;
mod standing;
mod strict;
mod transitions;
mod unconverted;
mod wait_moves;
mod waits;
mod watching;
mod who;

use std::sync::Arc;

use attn_rt::docstore::DocumentsMemo;

pub use beds::PlantedFrom;
pub use continuations::{NoAnswer, Purpose};
pub use dispatches::active_crown;
pub use error::{Error, Result, refuse};
pub use executions::merge as merge_execution;
pub use listing::ListAsked;
pub use log::LogEntry;
pub use notes::NewNote;
pub use parties::{ViewLiveness, wait_of};
pub use planting::NewSeed;
pub use push::{ClientGarden, is_beds_fact, is_seeds_fact};
pub use read::GardenRead;
pub use resume::{ReopenPlan, ResumeCause, ResumeError, SeedResumed};
pub use roles::validate_pending_bells;
pub use seed_files::seed_file_name;
pub use serving::register;
pub use transitions::MoveAsked;
pub use wait_moves::{CloseSelf, DEADLINE_SOURCE, WAKE_NOW_SOURCE, WaitAsked};

/// The namespace of the garden's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    attn_garden::garden::NAMESPACE,
    "use attn seed commands to read or change work in your profile",
);

/// What the daemon keeps of its garden between commands.
#[derive(Default)]
pub struct Garden {
    seeds: DocumentsMemo<Arc<seeds::GardenSeeds>>,
    beds: DocumentsMemo<Arc<seeds::GardenBeds>>,
    /// Locked over reads and commits of the store, as Go's gardenWatchMu is.
    roles: tokio::sync::Mutex<i64>,
    /// Locked over the check that a bed is new or unchanged and the write that follows, as Go's gardenBedsMu is.
    bed_changes: tokio::sync::Mutex<()>,
    /// Locked from the check that a plot does not use a check id to the write that uses it, as Go's checkIDsMu is.
    check_ids: tokio::sync::Mutex<()>,
    dispatches: DocumentsMemo<Arc<dispatches::Dispatches>>,
    pub inline_edits: body::InlineEdits,
    /// The seeds that wait on a pull request of no session, each reported once.
    untracked_harvests: parking_lot::Mutex<std::collections::HashSet<String>>,
    /// Held while the files of a seed move, and until the garden knows of it.
    files: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// Whether the next send to the clients has to look for seeds that changed.
    seeds_changed: std::sync::atomic::AtomicBool,
}
