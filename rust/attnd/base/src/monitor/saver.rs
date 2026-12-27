use attn_session_monitor::{SavedConversation, View};

pub fn store_turn_stamps(view: &View) -> attn_store::TurnStamps {
    let turn = &view.turn;
    attn_store::TurnStamps {
        opened_at: turn.opened_at,
        settled_at: turn.settled_at,
        snoozed_until: turn.snoozed_until,
        agent_at: turn.agent_at,
        requested_at: turn.requested_at,
        capture_at: turn.capture_at,
    }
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
