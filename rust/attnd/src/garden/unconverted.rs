//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[(
        "naming the outpost that a request came from",
        "a folder or a seed file that an agent on an outpost names is looked for at the home",
    )],
    ..Unconverted::NOTHING
};
