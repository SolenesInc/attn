pub mod activity;
pub mod activity_settings;
pub mod attention;
pub mod calls;
pub mod headless;
pub mod index;
pub mod presence;
pub mod starts;
pub mod title;
pub mod trace;

use std::collections::HashMap;
use std::sync::Arc;

use attn_session_monitor::{ConversationOutcomeKind, SavedConversation};

use crate::garden::parties::ViewLiveness;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::monitor::Monitors;

pub const CRASH_CONVERSATION_APPLIED: &str = "monitor-conversation-applied";

pub fn moved_the_view(kind: &ConversationOutcomeKind) -> bool {
    use ConversationOutcomeKind::{Opened, Shows};
    matches!(kind, Opened | Shows)
}

/// One conversation that is not in a list is how earlier versions saved it.
pub fn decode_pending(raw: &str) -> Vec<SavedConversation> {
    if raw.is_empty() {
        return Vec::new();
    }
    if let Ok(pending) = serde_json::from_str::<Option<Vec<SavedConversation>>>(raw) {
        return pending.unwrap_or_default();
    }
    let legacy = serde_json::from_str::<SavedConversation>(raw).ok();
    let legacy = legacy.filter(|one| !one.conversation.observation.native_id.is_empty());
    legacy.into_iter().collect()
}

#[methods]
impl Monitors {
    pub fn live_views(&self) -> HashMap<String, ViewLiveness> {
        self.index.live_views()
    }

    pub fn each(&self) -> Vec<Arc<attn_session_monitor::Monitor>> {
        let monitors = self.index.each().into_iter();
        monitors.map(|(_, monitor)| monitor).collect()
    }
}
