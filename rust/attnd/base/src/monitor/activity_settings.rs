use attn_rt::golang::zero_if_null;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

const WATCHING_SECONDS: i64 = 120;

const PRESENT_SECONDS: i64 = 300;

const INTERVAL_MIN_SECONDS: i64 = 30;

const INTERVAL_MAX_SECONDS: i64 = 3600;

/// The one JSON value of a setting, whose null is the default.
pub fn one_value<T: Default + DeserializeOwned>(raw: &str) -> Result<T, String> {
    if raw.trim_start().starts_with('[') {
        return Err("a list is no settings object".into());
    }
    let value: Option<T> = serde_json::from_str(raw).map_err(|err| err.to_string())?;
    Ok(value.unwrap_or_default())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActivityIntervals {
    #[serde(deserialize_with = "zero_if_null")]
    pub watching: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub present: i64,
}

impl Default for ActivityIntervals {
    fn default() -> ActivityIntervals {
        ActivityIntervals {
            watching: WATCHING_SECONDS,
            present: PRESENT_SECONDS,
        }
    }
}

impl ActivityIntervals {
    pub fn read(raw: &str) -> Result<ActivityIntervals, String> {
        if raw.trim().is_empty() {
            return Ok(ActivityIntervals::default());
        }
        let intervals: ActivityIntervals =
            one_value(raw).map_err(|err| format!("invalid session activity intervals: {err}"))?;
        Ok(ActivityIntervals {
            watching: bounded(intervals.watching, WATCHING_SECONDS),
            present: bounded(intervals.present, PRESENT_SECONDS),
        })
    }
}

fn bounded(seconds: i64, fallback: i64) -> i64 {
    if seconds <= 0 {
        return fallback;
    }
    seconds.clamp(INTERVAL_MIN_SECONDS, INTERVAL_MAX_SECONDS)
}
