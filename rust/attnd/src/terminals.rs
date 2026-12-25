pub mod awaited;
mod bindings;
mod commands_terminal;
mod held_terminals;
mod kitty;
mod live_terminals;
mod pty_size_owner;
mod registry;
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

pub use bindings::TERMINAL_BINDINGS_UPDATED;
pub use pty_size_owner::{ClientId, PtySize};
pub use registry::{Exiting, Terminals};
pub use terminal_commands::typed_shell_input;
pub use terminal_end::{TerminalEnds, gone, no_such_terminal, signal_name};
pub use ws_pty::{MAX_PTY_DIM_VALUE, Unanswered};

pub use terminal_start::{MachineLaunch, with_lifecycle_id};
pub use terminal_stream::TerminalStream;

use crate::daemon::Features;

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
