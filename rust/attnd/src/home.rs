mod analytics;
mod analytics_ingest;
mod analytics_mirror;
mod analytics_records;
mod analytics_runs;
mod analytics_samples;
mod analytics_ship;
mod awaited;
pub mod brout;
mod brout_manage;
mod command_usage;
mod commands_vent;
mod home_update;
mod notice_runs;
mod notifications;
mod unconverted;
mod update_outposts;
mod update_run;
mod update_status;
mod vents;
mod ws_tasks;

pub use analytics::AppIdentity;
pub use awaited::settle_home_move_at_start;
pub use notifications::{NOTIFICATIONS_UPDATED, task_failure};
pub use vents::VENTS_UPDATED;
pub use ws_tasks::{JobOwners, job_subject};

use crate::daemon::Features;

/// What the daemon keeps for this feature.
#[derive(Default)]
pub struct Home {
    pub brout: brout::Brout,
    pub analytics: analytics::Analytics,
    pub updates: update_run::Updates,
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
    home_update::register(f);
    update_outposts::register(f);
    update_run::register(f);
    ws_tasks::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
