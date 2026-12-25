use attn_machine::jobs::Runner;
use attn_protocol::ModelCallReportMessage;

use crate::daemon::Daemon;

pub const CONVERSATION_KEEP_KIND: &str = "conversation_keep";

impl Daemon {
    /// Queues a look at the conversations that wait to be kept. None is kept yet, so nothing waits.
    pub async fn keep_conversations_at_start(&self, _: &Runner) {}
}

#[expect(dead_code, reason = "no compaction is kept yet")]
pub struct PluginCompactTarget {
    pub plugin: String,
    pub run: String,
    pub conversation: String,
}

/// Agents that compact and close, and reports to the home. None does yet.
impl Daemon {
    pub async fn enqueue_home_report(&self, _: ModelCallReportMessage) {}

    pub async fn notify_supervisor_close(&self, _: &str, _: &str) {}

    pub async fn kick_compacting_close(&self, _: &str) {}

    pub async fn forget_compaction(&self, _: &str) {}

    pub fn bind_compaction(&self, _: &str, _: &str, _: &PluginCompactTarget) -> bool {
        false
    }

    pub fn unbind_compaction(&self, _: &str, _: &str, _: &PluginCompactTarget) {}
}
