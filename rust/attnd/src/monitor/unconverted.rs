//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    machine: &[
        "chat_link_path",
        "compacting_close_begin",
        "compacting_close_check",
        "compacting_close_finish",
        "session_input_reopened",
    ],
    ..Unconverted::NOTHING
};
