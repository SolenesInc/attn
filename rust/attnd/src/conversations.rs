mod agent_peek;
pub mod awaited;
pub mod conversation_keep;
mod conversation_ledger;
mod home_reports;
mod session_reopen;
mod supervisor_close_notification;
mod unconverted;

pub use awaited::session_snooze_instant;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    agent_peek::register(f);
    conversation_keep::register(f);
    conversation_ledger::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}

/// What this feature keeps while the daemon runs.
#[derive(Default)]
pub struct Conversations {
    /// Held over a whole pass, so that the copies and what the store says of them change together.
    keeping: tokio::sync::Mutex<()>,
    home_reports: home_reports::HomeReports,
}
