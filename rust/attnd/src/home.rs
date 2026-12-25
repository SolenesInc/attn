mod awaited;
mod notifications;
mod unconverted;
mod ws_tasks;

pub use awaited::settle_home_move_at_start;
pub use notifications::NOTIFICATIONS_UPDATED;
pub use ws_tasks::JobOwners;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    notifications::register(f);
    ws_tasks::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
