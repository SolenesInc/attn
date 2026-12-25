use attn_harness::harness::{Availability, ConversationRef, Kind};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;

use crate::daemon::Daemon;

impl Daemon {
    /// Whether a resume in a session of that kind could pick the conversation up.
    pub async fn conversation_resumable(
        &self,
        mut conversation: ConversationRef,
        kind: Kind,
    ) -> Availability {
        if !self.knows_harness(&conversation.harness) {
            return Availability {
                reason: format!(
                    "agent {} is not installed here, so its conversation cannot be resumed",
                    quote(&conversation.harness)
                ),
                ..Availability::default()
            };
        }
        if conversation.profile.is_empty() && !conversation.session.is_empty() {
            let owner = self.store.session_profile_id(&conversation.session).await;
            conversation.profile = owner.unwrap_or_default();
        }
        let Ok(adapter) = self.adapter(&conversation.harness, kind) else {
            return Availability::default();
        };
        let conversations = adapter.conversations();
        let asked = [conversation];
        let mut found = conversations.check(&CancelCtx::background(), &asked).await;
        found.remove(&asked[0]).unwrap_or_default()
    }
}
