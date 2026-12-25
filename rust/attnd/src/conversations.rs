mod agent_close;
mod agent_peek;
pub mod awaited;
mod commands_session;
mod commands_session_tree;
pub mod conversation_keep;
mod conversation_ledger;
mod home_reports;
mod session_ledger;
mod session_reopen;
mod session_reopen_machine;
mod session_reopen_resolver;
mod session_transcript;
mod supervisor_close_notification;
mod unconverted;

use std::sync::OnceLock;

use attn_protocol::ReopenWorktreeResult;

pub use self::commands_session::session_snooze_instant;
use self::home_reports::HomeReportQueue;
use self::session_reopen::BranchInspection;
pub use self::session_reopen::{NoReturn, WorktreeReturn};
use self::session_reopen_resolver::ReopenBranchKey;
use crate::daemon::Features;
use crate::daemon::shared_call::SharedCalls;

pub fn register(f: &mut Features) {
    agent_close::register(f);
    agent_peek::register(f);
    commands_session::register(f);
    conversation_keep::register(f);
    conversation_ledger::register(f);
    session_ledger::register(f);
    session_reopen_machine::register(f);
    session_transcript::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}

/// What this feature keeps while the daemon runs.
#[derive(Default)]
pub struct Conversations {
    /// Held over a whole pass, so that the copies and what the store says of them change together.
    keeping: tokio::sync::Mutex<()>,
    reports: HomeReportQueue,
    returning: OnceLock<SharedCalls<String, ReopenWorktreeResult>>,
    branches: OnceLock<SharedCalls<ReopenBranchKey, BranchInspection>>,
}
