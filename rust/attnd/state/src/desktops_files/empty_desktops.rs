use std::time::{Duration, SystemTime};

use attn_rt::clock::FuncTimer;
use attn_rt::golang;
use parking_lot::Mutex;

/// Outlasts a launch picked from an empty desktop's launcher after the user moves on. Tests that cannot fake the clock
/// shorten it with ATTN_EMPTY_DESKTOP_GRACE.
const EMPTY_DESKTOP_GRACE: Duration = Duration::from_secs(30);

pub struct EmptyDesktopRemoval {
    pub grace: Duration,
    /// The timer that waits, and when it is due.
    pub waiting: Mutex<Option<(FuncTimer, SystemTime)>>,
}

impl Default for EmptyDesktopRemoval {
    fn default() -> EmptyDesktopRemoval {
        let set = std::env::var("ATTN_EMPTY_DESKTOP_GRACE").unwrap_or_default();
        EmptyDesktopRemoval {
            grace: golang::parse_duration(&set).unwrap_or(EMPTY_DESKTOP_GRACE),
            waiting: Mutex::default(),
        }
    }
}
