//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[(
        "refreshing the installed workflow skill when the roles change",
        "it stays as it is until a delegation to that harness starts",
    )],
    ..Unconverted::NOTHING
};
