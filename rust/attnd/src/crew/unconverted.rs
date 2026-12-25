//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    steps: &[Step::SettleAllRoutines],
    parts: &[(
        "a bot hears of the turns that end in its chats, and a routine of its runs",
        "no chat runs here yet",
    )],
    ..Unconverted::NOTHING
};
