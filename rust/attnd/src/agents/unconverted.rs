//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[(
        "the 10 s and the 64 KiB that a request's headers may take",
        "a peer that never ends its headers keeps its connection, and headers over 408 KiB are refused",
    )],
    ..Unconverted::NOTHING
};
