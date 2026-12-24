use std::time::{Duration, SystemTime};

/// Healthy agents read p99.5 60s after a ring.
pub const ATTEMPT_DELAY: Duration = Duration::from_secs(5 * 60);
/// One ring suffices for 99%+; repeats were outages.
pub const MAX_ATTEMPTS: usize = 3;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Receipt {
    pub item_id: String,
    pub rang: bool,
    pub outstanding: bool,
    pub detail: String,
}

/// When to ring again after the last attempt.
pub fn due(last: Option<SystemTime>, now: SystemTime) -> SystemTime {
    last.map_or(now, |last| now.max(last + ATTEMPT_DELAY))
}
