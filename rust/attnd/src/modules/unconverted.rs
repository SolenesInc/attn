//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    catalog: &[
        "artifact list",
        "artifact publish",
        "artifact show",
        "artifact withdraw",
    ],
    gateway: &["artifact_comment"],
    bridge_channels: &["artifact"],
    ..Unconverted::NOTHING
};
