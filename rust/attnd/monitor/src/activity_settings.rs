//! How often a session's line of activity is written, and which model writes it, as the settings say.

use std::time::Duration;

use attn_rt::golang::zero_if_null;
use serde::Deserialize;

use crate::presence::PresenceTier;
use attnd_base::monitor::activity_settings::{ActivityIntervals, one_value};
use attnd_macros::methods;

const PRESENCE_IDLE_SECONDS: i64 = 90;

// Input in another app reaches the daemon only at the app's next 30 s
// heartbeat (measured 30.00 s apart in the daemon log, Linux, 2026-12-01),
// so the limit must outlast one heartbeat with room for a late one.
const PRESENCE_IDLE_MIN_SECONDS: i64 = 60;

const PRESENCE_IDLE_MAX_SECONDS: i64 = 3600;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActivityConfig {
    #[serde(deserialize_with = "zero_if_null")]
    pub agent: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub model: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub effort: String,
}

impl ActivityConfig {
    /// As it is written, before anyone asks whether its harness is there. No agent is an empty one.
    pub fn read(raw: &str) -> Result<ActivityConfig, String> {
        if raw.trim().is_empty() {
            return Ok(ActivityConfig::default());
        }
        let config: ActivityConfig = one_value(raw)
            .map_err(|err| format!("invalid session activity configuration: {err}"))?;
        Ok(ActivityConfig {
            agent: config.agent.to_lowercase().trim().into(),
            model: config.model.trim().into(),
            effort: config.effort.to_lowercase().trim().into(),
        })
    }
}

#[methods]
impl ActivityIntervals {
    /// None while nobody is there to read the line.
    pub fn at(self, tier: PresenceTier) -> Option<Duration> {
        let seconds = match tier {
            PresenceTier::Away => return None,
            PresenceTier::Present => self.present,
            PresenceTier::Watching => self.watching,
        };
        Some(Duration::from_secs(seconds.unsigned_abs()))
    }
}

pub(super) fn check_presence_idle(raw: &str) -> Result<(), String> {
    let limits = PRESENCE_IDLE_MIN_SECONDS..=PRESENCE_IDLE_MAX_SECONDS;
    let seconds: Result<i64, _> = raw.trim().parse();
    let seconds =
        seconds.map_err(|_| "session activity presence idle must be a whole number".to_string())?;
    match limits.contains(&seconds) {
        true => Ok(()),
        false => Err(format!(
            "session activity presence idle must be between {} and {}",
            limits.start(),
            limits.end()
        )),
    }
}

pub(super) fn presence_idle_limit(raw: &str) -> Duration {
    let seconds = raw.trim().parse().ok();
    let seconds = seconds.filter(|seconds| (1..=PRESENCE_IDLE_MAX_SECONDS).contains(seconds));
    let seconds = seconds.unwrap_or(PRESENCE_IDLE_SECONDS);
    Duration::from_secs(seconds.max(PRESENCE_IDLE_MIN_SECONDS).unsigned_abs())
}
