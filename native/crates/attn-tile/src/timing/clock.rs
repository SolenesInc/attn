#![expect(
    clippy::disallowed_methods,
    reason = "module code is timed on the platform's monotonic clock, which no test clock stands in for"
)]

use std::time::Instant;

pub(crate) fn now() -> Instant {
    Instant::now()
}
