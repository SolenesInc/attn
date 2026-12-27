pub const CONVERSATION_KEEP_KIND: &str = "conversation_keep";

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConversationKey {
    pub agent: String,
    pub resume_id: String,
}

impl ConversationKey {
    pub fn new(agent: &str, resume_id: &str) -> ConversationKey {
        ConversationKey {
            agent: agent.into(),
            resume_id: resume_id.into(),
        }
    }
}

impl std::fmt::Display for ConversationKey {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "{}/{}", self.agent, self.resume_id)
    }
}
