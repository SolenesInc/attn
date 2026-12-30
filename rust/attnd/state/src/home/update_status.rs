use std::time::SystemTime;

use attn_links::selfupdate::Line;

/// What the last look for a release found.
#[derive(Default)]
pub struct Availability {
    pub version: String,
    pub url: String,
    pub checked_at: Option<SystemTime>,
    pub last_error: String,
    pub line: Option<Line>,
    pub generation: u64,
}
