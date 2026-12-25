//! Go's time.Location, and the calendar as its time.Date counts it.

use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{self, Civil, civil_utc};
use jiff::Timestamp;
use jiff::tz::TimeZone;

pub struct Zone {
    pub name: String,
    rules: TimeZone,
}

const SOURCES: [&str; 4] = [
    "/usr/share/zoneinfo",
    "/usr/share/lib/zoneinfo",
    "/usr/lib/locale/TZ",
    "/etc/zoneinfo",
];

impl Zone {
    pub fn utc() -> Zone {
        Zone {
            name: "UTC".into(),
            rules: TimeZone::UTC,
        }
    }

    /// Go's time.RFC3339 of the instant in this zone.
    pub fn rfc3339(&self, instant: SystemTime) -> String {
        let past_utc = self.offset(unix(instant));
        let written = golang::rfc3339(at(unix(instant) + past_utc));
        if past_utc == 0 {
            return written;
        }
        let (sign, minutes) = (if past_utc < 0 { '-' } else { '+' }, past_utc.abs() / 60);
        let wall = written.trim_end_matches('Z');
        format!("{wall}{sign}{:02}:{:02}", minutes / 60, minutes % 60)
    }

    /// Go's time.Local.
    pub fn local() -> Zone {
        Zone {
            name: "Local".into(),
            rules: TimeZone::system(),
        }
    }

    /// Go's time.LoadLocation with its error texts.
    pub fn load(fs: &Fs, name: &str) -> Result<Zone, String> {
        let zone = |rules| Zone {
            name: name.into(),
            rules,
        };
        match name {
            "" | "UTC" => {
                return Ok(Zone::utc());
            }
            "Local" => return Ok(Zone::local()),
            _ if name.starts_with(['/', '\\']) || name.contains("..") => {
                return Err("time: invalid location name".into());
            }
            _ => {}
        }
        let mut failed = None;
        let given = std::env::var("ZONEINFO").ok().filter(|dir| !dir.is_empty());
        let given = given.as_deref().into_iter().map(|dir| (dir, true));
        for (dir, is_given) in given.chain(SOURCES.map(|dir| (dir, false))) {
            let found = match fs.read(format!("{dir}/{name}")) {
                Ok(data) => TimeZone::tzif(name, &data)
                    .map_err(|_| Some("malformed time zone information".to_owned())),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(None),
                Err(err) => Err(Some(os_error(&err))),
            };
            match found {
                Ok(rules) => return Ok(zone(rules)),
                Err(_) if is_given => {}
                Err(why) => failed = failed.or(why),
            }
        }
        Err(failed.unwrap_or_else(|| format!("unknown time zone {name}")))
    }

    /// Seconds east of UTC.
    pub fn offset(&self, unix: i64) -> i64 {
        self.rules.to_offset(instant(unix)).seconds().into()
    }

    /// When the clock is next set to another offset.
    pub fn next_change(&self, unix: i64) -> Option<i64> {
        let next = self.rules.following(instant(unix)).next()?;
        Some(next.timestamp().as_second())
    }

    pub fn abbreviation(&self, unix: i64) -> String {
        let info = self.rules.to_offset_info(instant(unix));
        info.abbreviation().to_owned()
    }

    pub fn civil(&self, unix: i64) -> Civil {
        civil_utc(at(unix + self.offset(unix)))
    }

    /// Go's time.Date: a month or a day past its end counts on, and a time that the clock skips or shows twice is read
    /// with the offset that holds at that many seconds in UTC, or with the one that holds a moment later.
    pub fn date(&self, year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
        let wall = days(year, month) * 86_400 + (day - 1) * 86_400 + hour * 3_600 + minute * 60;
        match self.offset(wall) {
            0 => wall,
            offset => wall - self.offset(wall - offset),
        }
    }
}

/// From 1970 to the first of the month, counted from January of the year.
fn days(year: i64, month: i64) -> i64 {
    let (year, month) = (
        year + (month - 1).div_euclid(12),
        (month - 1).rem_euclid(12) + 1,
    );
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let of_era = shifted.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// From 0, a Sunday.
pub fn weekday(civil: &Civil) -> i64 {
    let day = days(civil.year, civil.month.into()) + i64::from(civil.day) - 1;
    (day + 4).rem_euclid(7)
}

fn instant(unix: i64) -> Timestamp {
    let fitting = unix.clamp(
        Timestamp::MIN.as_second() + 1,
        Timestamp::MAX.as_second() - 1,
    );
    Timestamp::from_second(fitting).expect("the seconds are within the bounds")
}

/// Whole seconds since 1970, rounded down.
pub fn unix(at: SystemTime) -> i64 {
    match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => after.as_secs() as i64,
        Err(before) => {
            let before = before.duration();
            -(before.as_secs() as i64) - i64::from(before.subsec_nanos() > 0)
        }
    }
}

pub fn at(unix: i64) -> SystemTime {
    let seconds = std::time::Duration::from_secs(unix.unsigned_abs());
    match unix < 0 {
        true => SystemTime::UNIX_EPOCH - seconds,
        false => SystemTime::UNIX_EPOCH + seconds,
    }
}
