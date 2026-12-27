use attn_session_monitor::ConversationOutcomeKind;

pub const CRASH_CONVERSATION_APPLIED: &str = "monitor-conversation-applied";

pub fn moved_the_view(kind: ConversationOutcomeKind) -> bool {
    use ConversationOutcomeKind::{Opened, Shows};
    matches!(kind, Opened | Shows)
}
