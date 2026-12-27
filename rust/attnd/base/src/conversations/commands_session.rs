use std::time::{Duration, SystemTime};

use attn_asks::automation::zone;
use attn_asks::automation::zone::Zone;
use attn_foundation::command::{CODE_BAD_UNTIL, HandlerError, refuse};
use attn_foundation::protocol::parse_duration;
use attn_rt::golang::{parse_rfc3339, quote};

const SATURDAY: i64 = 6;

const MONDAY: i64 = 1;

/// The instant that a person or an agent names for the end of a snooze or a bell.
pub fn session_snooze_instant(raw: &str, now: SystemTime) -> Result<SystemTime, HandlerError> {
    let zone = &Zone::local();
    let raw = raw.trim();
    let bad = |why: &str| -> HandlerError {
        refuse(CODE_BAD_UNTIL, format!("{{until}} {}{why}", quote(raw))).into()
    };
    if let Some(at) = parse_rfc3339(raw) {
        if at <= now {
            return Err(bad(" is in the past; choose a future instant"));
        }
        return Ok(at);
    }
    if let Ok(nanos) = parse_duration(raw) {
        return match u64::try_from(nanos) {
            Ok(nanos) if nanos > 0 => Ok(now + Duration::from_nanos(nanos)),
            _ => Err(bad(" must be a positive duration")),
        };
    }
    let shape = " must be an RFC3339 instant, a duration like 1h, or tomorrow, saturday or monday (optionally HH:MM)";
    let lower = raw.to_lowercase();
    let mut parts = lower.split_whitespace();
    let (Some(day), clock, None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad(shape));
    };
    let (hour, minute) = match clock {
        None => (9, 0),
        Some(clock) => clock_time(clock).ok_or_else(|| bad(": use HH:MM for the local time"))?,
    };
    let today = zone.civil(zone::unix(now));
    let until_weekday = |weekday: i64| (weekday - zone::weekday(&today) + 7) % 7;
    let days = match day {
        "tomorrow" => 1,
        "saturday" => until_weekday(SATURDAY),
        "monday" => until_weekday(MONDAY),
        _ => return Err(bad(shape)),
    };
    let day = i64::from(today.day) + days;
    let on = |day| zone::at(zone.date(today.year, today.month.into(), day, hour, minute));
    let at = on(day);
    Ok(if at > now { at } else { on(day + 7) })
}

/// Go's time.Parse of 15:04, which takes an hour of one digit.
fn clock_time(text: &str) -> Option<(i64, i64)> {
    let (hour, minute) = text.split_once(':')?;
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if !(1..=2).contains(&hour.len()) || minute.len() != 2 || !digits(hour) || !digits(minute) {
        return None;
    }
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some((hour, minute))
}
