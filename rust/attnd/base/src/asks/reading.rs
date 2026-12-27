use attn_store::Ask;

/// A stored ask with what the clients get of it. The profile is empty when the ask is nobody's any more.
pub struct ShownAsk {
    pub stored: Ask,
    pub wire: attn_protocol::Ask,
    pub profile: String,
}

impl ShownAsk {
    pub fn shown_in(&self, profile: &str) -> bool {
        !profile.is_empty() && self.profile == profile
    }
}

pub fn some_text(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}
