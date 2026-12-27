const SESSION: &str = "session:";

const CONVERSATION: &str = "conversation:";

/// What a user calls a conversation by: its own id, or the session that was in it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Either,
    Session,
    Conversation,
}

impl Named {
    pub fn split(id: &str) -> (Named, &str) {
        if let Some(id) = id.strip_prefix(SESSION) {
            return (Named::Session, id);
        }
        match id.strip_prefix(CONVERSATION) {
            Some(id) => (Named::Conversation, id),
            None => (Named::Either, id),
        }
    }
}
