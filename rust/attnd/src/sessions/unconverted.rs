//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[
        (
            "running Codex's update in a terminal tile, for the Install button of its notification",
            "no tile opens, and the answer says that the daemon runs only the commands it has converted",
        ),
        (
            "chats",
            "the start is refused, and its error names what is not converted",
        ),
    ],
    ..Unconverted::NOTHING
};
