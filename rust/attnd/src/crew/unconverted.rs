//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["automation_cleanup", "automation_run", "routine_run"],
    catalog: &["automation cleanup", "automation run", "routine run"],
    steps: &[Step::RecoverAutomations, Step::SettleAllRoutines],
    jobs: &["automation_retention_sweep", "automation_schedule"],
    ..Unconverted::NOTHING
};
