//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    parts: &[(
        "the catalog of harnesses, and the models of one",
        "the app gets the harnesses that Go names for a machine where none is installed, and an agent of a plugin is not among them",
    )],
    ..Unconverted::NOTHING
};
