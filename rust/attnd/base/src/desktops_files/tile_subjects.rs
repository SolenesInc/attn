use attn_protocol::{Session, session_id};

/// What a person calls the session: its label, its title, or the start of its id.
pub fn session_display_name(session: &Session) -> String {
    let label = session.label.trim();
    if !label.is_empty() {
        return label.into();
    }
    let title = session.title.clone().filter(|title| !title.is_empty());
    title.unwrap_or_else(|| session_id::short(session.id.as_str()).into_owned())
}
