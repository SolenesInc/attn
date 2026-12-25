//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["retry_launch", "session_reopen"],
    socket: &["session_reopen"],
    catalog: &["session reopen"],
    ..Unconverted::NOTHING
};
