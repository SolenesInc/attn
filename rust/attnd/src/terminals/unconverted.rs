//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    bridge_channels: &["attach"],
    steps: &[Step::SettleAskTerminals],
    parts: &[(
        "ending the shell that an ask held, once the ask is closed",
        "the shell runs on in no place until its program ends",
    )],
    ..Unconverted::NOTHING
};
