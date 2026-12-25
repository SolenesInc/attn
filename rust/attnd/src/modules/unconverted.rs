//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[(
        "naming the outpost that a program drawing a surface over a stream runs on",
        "its surface shows no machine: a socket command does not carry the outpost it came from yet",
    )],
    ..Unconverted::NOTHING
};
