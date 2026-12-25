use attn_machine::jobs::Runner;

use crate::daemon::Daemon;

pub const CONVERSATION_KEEP_KIND: &str = "conversation_keep";

impl Daemon {
    /// Queues a look at the conversations that wait to be kept. None is kept yet, so nothing waits.
    pub async fn keep_conversations_at_start(&self, _: &Runner) {}
}
