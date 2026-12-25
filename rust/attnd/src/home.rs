mod analytics;
mod analytics_bot_chat;
mod analytics_ingest;
mod analytics_mirror;
mod analytics_records;
mod analytics_runs;
mod analytics_samples;
mod analytics_ship;
pub mod brout;
mod brout_manage;
mod command_usage;
mod commands_vent;
mod home_fix;
mod home_move;
mod home_move_unit;
mod home_move_wrap_up;
mod home_paths;
mod home_update;
mod move_check_terminals;
mod notice_runs;
mod notifications;
mod unconverted;
mod update_outposts;
mod update_run;
mod update_status;
mod vents;
mod ws_tasks;

pub use analytics::AppIdentity;
pub use home_move::{Answered, exit_for_move, home_move_result, settle_home_move_at_start};
pub use home_move_unit::{at, write_private};
pub use notifications::{NOTIFICATIONS_UPDATED, task_failure};
pub use vents::VENTS_UPDATED;
pub use ws_tasks::{JobOwners, job_subject};

use parking_lot::Mutex;

use crate::daemon::Features;

/// What the daemon keeps for this feature.
#[derive(Default)]
pub struct Home {
    pub brout: brout::Brout,
    pub analytics: analytics::Analytics,
    pub updates: update_run::Updates,
    pub paths_push: Mutex<home_paths::Push>,
    pub moves: home_move::HomeMoves,
    pub move_check_terminals: move_check_terminals::MoveCheckTerminals,
}

pub fn register(f: &mut Features) {
    brout::register(f);
    brout_manage::register(f);
    analytics::register(f);
    analytics_samples::register(f);
    analytics_ship::register(f);
    notice_runs::register(f);
    notifications::register(f);
    vents::register(f);
    commands_vent::register(f);
    home_paths::register(f);
    home_fix::register(f);
    home_move::register(f);
    move_check_terminals::register(f);
    home_update::register(f);
    update_outposts::register(f);
    update_run::register(f);
    ws_tasks::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
