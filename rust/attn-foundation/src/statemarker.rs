use std::sync::LazyLock;

use attn_protocol::go_values::{STATE_IDLE, STATE_WAITING_INPUT};
use attn_rt::golang::quote;
use regex::Regex;

pub const STATES: [&str; 2] = [STATE_WAITING_INPUT, STATE_IDLE];

const MARKER_PATTERN: &str = r"<!--[\t\n\f\r ]*attn:state=([A-Za-z_]+)[\t\n\f\r ]*-->";

static MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(MARKER_PATTERN).expect("the pattern is valid"));

static MARKER_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\A{MARKER_PATTERN}")).expect("the pattern is valid"));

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

pub fn has_other_words(mut text: &str) -> bool {
    loop {
        text = text.trim_start();
        if text.is_empty() {
            return false;
        }
        if !text.starts_with("<!--") {
            return true;
        }
        match MARKER_START.find(text) {
            Some(m) => text = &text[m.end()..],
            None => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_other_words_matches_strip_across_marker_shapes() {
        let cases = [
            "",
            "   \n\t\u{00a0}  ",
            "hello",
            "hello <!-- attn:state=idle -->",
            "<!-- attn:state=idle -->",
            "  <!-- attn:state=idle -->  \n",
            "<!-- attn:state=idle -->\n<!-- attn:state=waiting_input -->",
            "<!-- attn:state=idle --> hi",
            "<!-- not a state marker -->",
            "<!--<!-- attn:state=idle -->",
        ];
        for text in cases {
            assert_eq!(
                has_other_words(text),
                !strip(text).trim().is_empty(),
                "mismatch for {text:?}"
            );
        }
    }
}
