//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["machine_load"],
    parts: &[(
        "each machine's record of its own load over the last hour (machine_load.go)",
        "no machine keeps its load, so the Machines tile's river has no past",
    )],
    ..Unconverted::NOTHING
};
