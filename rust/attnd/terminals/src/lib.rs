mod awaited;
mod bindings;
mod commands_terminal;
mod held_terminals;
mod kitty;
mod live_terminals;
mod prelude;
mod pty_size_owner;
pub mod registry;
mod support_snapshot;
mod terminal_build;
mod terminal_commands;
mod terminal_end;
mod terminal_identity;
mod terminal_machine;
mod terminal_restart;
mod terminal_start;
mod terminal_stream;
mod terminal_titles;
mod ws_pty;

use crate::prelude::*;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    bindings::register(f);
    commands_terminal::register(f);
    held_terminals::register(f);
    kitty::register(f);
    support_snapshot::register(f);
    terminal_build::register(f);
    terminal_commands::register(f);
    terminal_machine::register(f);
    terminal_restart::register(f);
    terminal_start::register(f);
    terminal_stream::register(f);
    ws_pty::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::terminals::TerminalsInterfaceTable =
    attnd_api::provide_terminals!();
