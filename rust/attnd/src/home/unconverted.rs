//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "decline_update",
        "home_fix",
        "home_move",
        "home_move_rollback",
        "home_move_status",
        "home_path_set",
        "home_paths",
        "start_update",
    ],
    socket: &[
        "decline_update",
        "drop_outpost_copy",
        "home_dial_status",
        "home_move",
        "home_move_rollback",
        "home_move_status",
        "join_home",
        "stage_fleet",
        "start_update",
        "update_request",
        "update_status",
    ],
    machine: &[
        "home_update_notice",
        "supply_outpost_build",
        "update_from_source",
    ],
    catalog: &["home fix", "home paths"],
    bridge_channels: &[
        "home-move-abort",
        "home-move-check",
        "home-move-commit",
        "home-move-stage",
    ],
    steps: &[
        Step::FailRunOfOtherMachines,
        Step::ReconcileUpdateRun,
        Step::ResumeHomeMove,
        Step::SettleEndedMove,
    ],
    ..Unconverted::NOTHING
};
