use std::sync::LazyLock;

use regex::Regex;

static AT_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.+?):[0-9]{1,7}(?:[:.][0-9]{1,7})?:?$").unwrap_or_else(|err| panic!("{err}"))
});

/// The path without the line and column a link names after it, as split_line_col in attn-term reads them.
pub fn without_line(path: &str) -> &str {
    let named = AT_LINE.captures(path).and_then(|named| named.get(1));
    named.map_or(path, |named| named.as_str())
}
