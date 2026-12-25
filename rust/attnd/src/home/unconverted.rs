//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "home_fix",
        "home_move",
        "home_move_rollback",
        "home_move_status",
        "home_path_set",
        "home_paths",
    ],
    socket: &[
        "drop_outpost_copy",
        "home_dial_status",
        "home_move",
        "home_move_rollback",
        "home_move_status",
        "join_home",
    ],
    catalog: &["home fix", "home paths"],
    bridge_channels: &[
        "home-move-abort",
        "home-move-check",
        "home-move-commit",
        "home-move-stage",
    ],
    steps: &[Step::ResumeHomeMove, Step::SettleEndedMove],
    ..Unconverted::NOTHING
};
