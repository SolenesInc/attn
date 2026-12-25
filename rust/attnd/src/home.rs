mod awaited;
mod brout;
mod brout_manage;
mod notifications;
mod unconverted;
mod ws_tasks;

pub use awaited::settle_home_move_at_start;
pub use notifications::NOTIFICATIONS_UPDATED;
pub use ws_tasks::JobOwners;

use crate::daemon::Features;

/// What the daemon keeps for this feature.
#[derive(Default)]
pub struct Home {
    pub brout: brout::Brout,
}

pub fn register(f: &mut Features) {
    brout::register(f);
    brout_manage::register(f);
    notifications::register(f);
    ws_tasks::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
