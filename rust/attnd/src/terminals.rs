mod awaited;
mod bindings;
mod identity;
mod pty_size_owner;
mod registry;
mod unconverted;
mod ws_pty;

pub use awaited::typed_shell_input;
pub use bindings::TERMINAL_BINDINGS_UPDATED;
pub use pty_size_owner::{ClientId, PtySize};
pub use registry::Terminals;
pub use ws_pty::MAX_PTY_DIM_VALUE;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    bindings::register(f);
    ws_pty::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
