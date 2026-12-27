pub mod beds;
pub mod body;
pub mod checks;
pub mod commands;
pub mod continuations;
pub mod dispatches;
pub mod edit_commands;
pub mod error;
pub mod executions;
pub mod file_transfers;
pub mod listing;
pub mod log;
pub mod notes;
pub mod parties;
pub mod places;
pub mod planting;
pub mod push;
pub mod read;
pub mod resume;
pub mod roles;
pub mod scope;
pub mod seed_files;
pub mod seeds;
pub mod strict;
pub mod transitions;
pub mod wait_moves;
pub mod waits;

/// The namespace of the garden's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    attn_garden::garden::NAMESPACE,
    "use attn seed commands to read or change work in your profile",
);
