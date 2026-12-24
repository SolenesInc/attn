use std::time::SystemTime;

use attn_rt::golang;

/// The text of a moment in a column that holds one or nothing.
pub(crate) fn turn_stamp(at: Option<SystemTime>) -> String {
    at.filter(|at| *at != golang::zero_time())
        .map(golang::sortable)
        .unwrap_or_default()
}

/// Go's parseStoreTime. What is no time reads as none, and so does Go's zero time.
pub(crate) fn parse_store_time(text: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(text).filter(|at| *at != golang::zero_time())
}
