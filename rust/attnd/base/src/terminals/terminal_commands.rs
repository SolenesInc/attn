use std::time::Duration;

use attn_foundation::command::{HandlerError, Refusal};
use attn_terminals::without_control_characters;

pub const FIRST_PROMPT_TRIPWIRE: Duration = Duration::from_secs(30);

pub const FIRST_PROMPT_RECEIPT: &str =
    "first prompt measured at 9-176 ms across fish, zsh and bash";

pub fn refusal(code: &str, message: String) -> HandlerError {
    Refusal {
        code: code.into(),
        message,
        ..Refusal::default()
    }
    .into()
}

/// The text as the keys that type it.
pub fn typed_shell_input(text: &str, reads_pastes: bool) -> String {
    let kept = without_control_characters(text).replace('\r', "");
    if reads_pastes {
        return format!("\x1b[200~{kept}\x1b[201~");
    }
    let mut typed = String::with_capacity(kept.len());
    for c in kept.chars() {
        if matches!(c, '\n' | '\t') {
            typed.push('\x16');
        }
        typed.push(c);
    }
    typed
}
