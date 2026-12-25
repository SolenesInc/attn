//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "automation_cleanup",
        "automation_run",
        "bot_new",
        "bot_remove",
        "bot_revert",
        "bot_set",
        "bot_versions_get",
        "routine_new",
        "routine_remove",
        "routine_revert",
        "routine_run",
        "routine_set",
    ],
    catalog: &[
        "automation cleanup",
        "automation run",
        "bot ls",
        "bot new",
        "bot remove",
        "bot revert",
        "bot set",
        "bot show",
        "routine ls",
        "routine new",
        "routine remove",
        "routine report",
        "routine revert",
        "routine run",
        "routine set",
        "routine show",
    ],
    steps: &[Step::RecoverAutomations, Step::SettleAllRoutines],
    jobs: &["automation_retention_sweep", "automation_schedule"],
    ..Unconverted::NOTHING
};
