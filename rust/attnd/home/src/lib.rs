mod analytics;
mod analytics_bot_chat;
mod analytics_ingest;
mod analytics_mirror;
mod analytics_records;
mod analytics_runs;
mod analytics_samples;
mod analytics_ship;
mod brout;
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
mod prelude;
mod update_outposts;
mod update_run;
mod update_status;
mod vents;
mod ws_tasks;

use crate::prelude::*;
use attnd_state::daemon::features::Features;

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
    update_status::register(f);
    ws_tasks::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::home::HomeInterfaceTable = attnd_api::provide_home!();
