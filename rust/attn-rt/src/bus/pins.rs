use std::collections::HashMap;
use std::time::Duration;

use super::{DEFAULT_RETENTION, Pin};
use crate::golang;

const RETENTION_ENV: &str = "ATTN_BUS_RETENTION";
const PIN_ALARM_AGE_ENV: &str = "ATTN_BUS_PIN_ALARM_AGE";
// Go's own number, unmeasured there too.
const DEFAULT_PIN_ALARM_AGE: Duration = Duration::from_secs(60 * 60);

struct Episode {
    cursor: i64,
    told: bool,
}

/// Which pins the user has been told of. A pin is told once, when a second check finds the cursor where the first left it.
#[derive(Default)]
pub struct PinEpisodes(HashMap<String, Episode>);

impl PinEpisodes {
    pub fn untold(&mut self, pins: Vec<Pin>) -> Vec<Pin> {
        self.0
            .retain(|consumer, _| pins.iter().any(|pin| pin.consumer == *consumer));
        pins.into_iter()
            .filter(|pin| match self.0.get_mut(&pin.consumer) {
                Some(episode) if episode.cursor == pin.cursor => {
                    !std::mem::replace(&mut episode.told, true)
                }
                _ => {
                    let episode = Episode {
                        cursor: pin.cursor,
                        told: false,
                    };
                    self.0.insert(pin.consumer.clone(), episode);
                    false
                }
            })
            .collect()
    }
}

fn from_env(name: &str) -> Option<(String, Result<i64, String>)> {
    let raw = std::env::var(name).unwrap_or_default();
    let raw = raw.trim();
    (!raw.is_empty()).then(|| (golang::quote(raw), golang::parse_duration_nanos(raw)))
}

pub fn retention_from_env(logf: impl Fn(String)) -> Duration {
    let default = golang::duration_string(DEFAULT_RETENTION);
    let refused = match from_env(RETENTION_ENV) {
        None => return DEFAULT_RETENTION,
        Some((_, Ok(nanos @ 1..))) => {
            let window = Duration::from_nanos(nanos.unsigned_abs());
            logf(format!(
                "bus: retention window set to {} by {RETENTION_ENV} (default {default})",
                golang::duration_string(window)
            ));
            return window;
        }
        Some((raw, Ok(_))) => format!("{raw} is not a positive window"),
        Some((raw, Err(err))) => format!("{raw} is not a duration ({err})"),
    };
    logf(format!(
        "bus: {RETENTION_ENV}={refused}; using the default {default}"
    ));
    DEFAULT_RETENTION
}

/// None when the alarm is off.
pub fn pin_alarm_age_from_env(logf: impl Fn(String)) -> Option<Duration> {
    let default = golang::duration_string(DEFAULT_PIN_ALARM_AGE);
    match from_env(PIN_ALARM_AGE_ENV) {
        None => Some(DEFAULT_PIN_ALARM_AGE),
        Some((_, Ok(nanos @ 1..))) => {
            let age = Duration::from_nanos(nanos.unsigned_abs());
            logf(format!(
                "bus: retention-pin alarm set to {} by {PIN_ALARM_AGE_ENV} (default {default})",
                golang::duration_string(age)
            ));
            Some(age)
        }
        Some((raw, Ok(_))) => {
            logf(format!(
                "bus: {PIN_ALARM_AGE_ENV}={raw} — the retention-pin alarm is off; a stuck consumer will grow the log unannounced"
            ));
            None
        }
        Some((raw, Err(err))) => {
            logf(format!(
                "bus: {PIN_ALARM_AGE_ENV}={raw} is not a duration ({err}); using the default {default}"
            ));
            Some(DEFAULT_PIN_ALARM_AGE)
        }
    }
}
