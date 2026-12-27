use attn_garden::garden::WaitRequest;

pub const DEADLINE_SOURCE: &str = "seed-wait-deadline";

pub const WAKE_NOW_SOURCE: &str = "seed-wait-wake-now";

/// What `seed wait` asks for a seed that it names by id.
#[derive(Default)]
pub struct WaitAsked {
    pub seed: String,
    pub session: String,
    pub wait: WaitRequest,
    pub pull_request_urls: Vec<String>,
    pub stay: bool,
    pub clear: bool,
    pub wake_now: bool,
}

/// The close of its own session that a wait asks for once it is written.
pub struct CloseSelf {
    pub session: String,
    pub reason: String,
    pub compact: bool,
}
