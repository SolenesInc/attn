use std::sync::LazyLock;

use attn_protocol::go_values::{STATE_IDLE, STATE_WAITING_INPUT};
use attn_rt::golang::quote;
use regex::Regex;

pub const STATES: [&str; 2] = [STATE_WAITING_INPUT, STATE_IDLE];

static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<!--[\t\n\f\r ]*attn:state=([A-Za-z_]+)[\t\n\f\r ]*-->")
        .expect("the pattern is valid")
});

/// The state that the last marker names, or None without one.
pub fn parse(text: &str) -> Result<Option<String>, String> {
    let Some(last) = MARKER.captures_iter(text).last() else {
        return Ok(None);
    };
    let state = last[1].to_ascii_lowercase();
    if !STATES.contains(&&state[..]) {
        return Err(format!(
            "state marker {} is not one of {}",
            quote(&state),
            STATES.join(", ")
        ));
    }
    Ok(Some(state))
}

pub fn strip(text: &str) -> String {
    if !MARKER.is_match(text) {
        return text.to_string();
    }
    let stripped = MARKER.replace_all(text, "");
    stripped.trim_end_matches([' ', '\t', '\r', '\n']).into()
}
