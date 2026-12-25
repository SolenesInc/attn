use std::sync::Arc;

use attn_machine::jobs::Runner;
use attn_protocol::Command;
use attn_rt::CancelCtx;
use serde::Serialize;
use serde_json::Value;

use crate::daemon::Daemon;

pub const CONVERSATION_KEEP_KIND: &str = "conversation_keep";

impl Daemon {
    /// Tells the home what happened here. Only at the home does it arrive yet.
    pub async fn enqueue_home_report<M>(self: &Arc<Self>, report: M)
    where
        M: Command + Serialize + Send + 'static,
    {
        let told = self
            .call::<M, Value>(&CancelCtx::background(), report)
            .await;
        if let Err(err) = told {
            self.logf(&format!("home report {}: {err}", M::CMD));
        }
    }

    /// Queues a look at the conversations that wait to be kept. None is kept yet, so nothing waits.
    pub async fn keep_conversations_at_start(&self, _: &Runner) {}
}
