//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[(
        "a phone's terminal on an outpost that went away",
        "no terminal of an outpost can be shown yet: the feature that converts them opens it again once the outpost answers",
    )],
    ..Unconverted::NOTHING
};
