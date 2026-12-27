pub mod agent_close_compact;
pub mod home_reports;
pub mod session_reopen;
pub mod session_reopen_resolver;

use std::sync::OnceLock;

use attn_protocol::ReopenWorktreeResult;

use crate::conversations::agent_close_compact::Compactions;
use crate::conversations::home_reports::HomeReportQueue;
use crate::conversations::session_reopen::BranchInspection;
use crate::conversations::session_reopen_resolver::ReopenBranchKey;
use crate::daemon::shared_call::SharedCalls;

/// What this feature keeps while the daemon runs.
#[derive(Default)]
pub struct Conversations {
    pub compactions: Compactions,
    /// Held over a whole pass, so that the copies and what the store says of them change together.
    pub keeping: tokio::sync::Mutex<()>,
    pub reports: HomeReportQueue,
    pub returning: OnceLock<SharedCalls<String, ReopenWorktreeResult>>,
    pub branches: OnceLock<SharedCalls<ReopenBranchKey, BranchInspection>>,
}
