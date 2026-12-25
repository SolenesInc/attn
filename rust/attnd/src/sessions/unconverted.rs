//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[(
        "chats",
        "the start is refused, and its error names what is not converted",
    )],
    ..Unconverted::NOTHING
};
