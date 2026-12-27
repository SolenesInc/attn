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
mod log;
mod notes;
mod paging;
mod parties;
mod patch_ops;
mod places;
mod planting;
mod prelude;
mod push;
mod read;
mod resume;
mod roles;
mod scope;
mod search;
mod seed_files;
mod seeds;
pub mod serving;
mod standing;
mod strict;
mod transitions;
mod wait_moves;
mod waits;
mod watching;
mod who;

use crate::prelude::*;

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::garden::GardenInterfaceTable =
    attnd_api::provide_garden!();
