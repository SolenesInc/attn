//! What attn may type into a terminal for someone else.

/// `text` with tabs and line breaks as its only control characters, so nothing in it presses a key or ends the
/// bracketed paste around it.
pub fn without_control_characters(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .collect()
}
