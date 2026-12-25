//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["code_nav_setup"],
    parts: &[
        (
            "reading a relative path or evidence on the outpost that the caller runs on",
            "no outpost is connected, so every caller runs on this machine",
        ),
        (
            "telling the outposts to forget the files of a deleted profile",
            "no outpost is connected, and each prunes its own cache",
        ),
    ],
    ..Unconverted::NOTHING
};
