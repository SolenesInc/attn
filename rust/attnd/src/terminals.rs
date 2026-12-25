pub mod awaited;
mod bindings;
mod live_terminals;
mod pty_settings;
mod pty_size_owner;
mod registry;
mod terminal_end;
mod terminal_identity;
mod terminal_machine;
mod unconverted;
mod ws_pty;

pub use bindings::TERMINAL_BINDINGS_UPDATED;
pub use registry::Terminals;
pub use terminal_end::{TerminalEnds, gone, no_such_terminal, signal_name};

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    bindings::register(f);
    terminal_machine::register(f);
    ws_pty::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
