//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    socket: &["drop_outpost_copy", "home_dial_status", "join_home"],
    ..Unconverted::NOTHING
};
