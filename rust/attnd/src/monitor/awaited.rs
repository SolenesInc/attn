use std::time::Duration;

use attn_foundation::setting;
use attn_machine::jobs::Job;
use serde::{Deserialize, Serialize};

use crate::daemon::Daemon;

pub const SESSION_ACTIVITY_KIND: &str = "session_activity";
pub const SESSION_TITLE_KIND: &str = "session_title";

pub const DEFAULT_AUTO_SETTLE_ARM_SECONDS: i64 = 30;
pub const DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS: i64 = 15;
pub const AUTO_SETTLE_ARM_SECONDS: (i64, i64) = (5, 3600);
pub const AUTO_SETTLE_COUNTDOWN_SECONDS: (i64, i64) = (3, 600);

const DEFAULT_PRESENCE_IDLE_SECONDS: u64 = 90;
// Input in another app reaches the daemon only at the app's next 30 s heartbeat (measured 30.00 s apart in the daemon log,
// Linux, 2026-12-01), so the limit must outlast one heartbeat with room for a late one.
const PRESENCE_IDLE_MIN_SECONDS: u64 = 60;
const PRESENCE_IDLE_MAX_SECONDS: u64 = 3600;

const INTERVAL_SECONDS: (i64, i64) = (30, 3600);
const DEFAULT_WATCHING_SECONDS: i64 = 120;
const DEFAULT_PRESENT_SECONDS: i64 = 300;

pub fn auto_settle_seconds(stored: &str, fallback: i64) -> i64 {
    let stored = stored.trim().parse().ok();
    stored.filter(|seconds| *seconds > 0).unwrap_or(fallback)
}

/// How often the activity of a session is read, while someone watches it and while they are only present.
#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActivityIntervals {
    pub watching: i64,
    pub present: i64,
}

impl Default for ActivityIntervals {
    fn default() -> Self {
        ActivityIntervals {
            watching: DEFAULT_WATCHING_SECONDS,
            present: DEFAULT_PRESENT_SECONDS,
        }
    }
}

pub fn parse_activity_intervals(raw: &str) -> Result<ActivityIntervals, String> {
    let mut intervals = ActivityIntervals::default();
    if !raw.trim().is_empty() {
        intervals = serde_json::from_str(raw)
            .map_err(|err| format!("invalid session activity intervals: {err}"))?;
    }
    let clamped = |seconds: i64, fallback: i64| match seconds {
        ..=0 => fallback,
        seconds => seconds.clamp(INTERVAL_SECONDS.0, INTERVAL_SECONDS.1),
    };
    Ok(ActivityIntervals {
        watching: clamped(intervals.watching, DEFAULT_WATCHING_SECONDS),
        present: clamped(intervals.present, DEFAULT_PRESENT_SECONDS),
    })
}

impl Daemon {
    /// How long after the last input the user still counts as present.
    pub fn presence_idle_limit(&self) -> Duration {
        let stored = self.setting(&setting::ACTIVITY_PRESENCE_IDLE_SECONDS);
        let seconds = stored.trim().parse().ok();
        let seconds = seconds.filter(|seconds| (1..=PRESENCE_IDLE_MAX_SECONDS).contains(seconds));
        let seconds = seconds.unwrap_or(DEFAULT_PRESENCE_IDLE_SECONDS);
        Duration::from_secs(seconds.max(PRESENCE_IDLE_MIN_SECONDS))
    }

    /// The profile of the monitored session that a job is about, when the store no longer has the session. No agent is
    /// monitored yet, and no job is about a shell.
    pub fn monitor_profile_owner(&self, _: &Job, _: &str) -> Option<String> {
        None
    }
}
