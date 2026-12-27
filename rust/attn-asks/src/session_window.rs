//! The window of time that `session list` is asked for.

use std::time::SystemTime;

use crate::automation::zone::{self, Zone};

use attn_rt::golang::{parse_rfc3339, quote, rfc3339_in};

use attn_foundation::command::{HandlerError, SessionListArgs, usage};

const PRESETS: &str = "30d, 7d, today, yesterday";

pub fn wanted(text: &str) -> Option<String> {
    Some(text.trim())
        .filter(|text| !text.is_empty())
        .map(Into::into)
}

/// The window that the arguments name, in the words that the ledger reads.
pub fn session_list_window(
    args: &SessionListArgs,
    zone: &Zone,
    now: SystemTime,
) -> Result<(Option<String>, Option<String>), HandlerError> {
    let preset = args.last.trim();
    if preset.is_empty() {
        let since = session_list_instant("since", &args.since, zone)?;
        let until = session_list_instant("until", &args.until, zone)?;
        return Ok((since, until));
    }
    if wanted(&args.since).is_some() || wanted(&args.until).is_some() {
        return Err(
            usage("{last} already names a window; pass {since}/{until} instead, not both").into(),
        );
    }
    let back = match preset {
        "today" => 0,
        "yesterday" => 1,
        "7d" => 6,
        "30d" => 29,
        _ => {
            return Err(usage(format!(
                "{{last}} {} is not a preset; pass one of: {PRESETS}",
                quote(preset)
            ))
            .into());
        }
    };
    let start = |back| in_zone(zone, local_day_start(zone, now, back));
    let until = (preset == "yesterday").then(|| start(0));
    Ok((Some(start(back)), until))
}

fn in_zone(zone: &Zone, unix: i64) -> String {
    rfc3339_in(zone::at(unix), zone.offset(unix))
}

/// Midnight, or the moment that a day without one begins.
fn local_day_start(zone: &Zone, now: SystemTime, days_back: i64) -> i64 {
    let today = zone.civil(zone::unix(now));
    let day = i64::from(today.day) - days_back;
    let at = |hour| zone.date(today.year, today.month.into(), day, hour, 0);
    let (start, noon) = (at(0), at(12));
    if zone.civil(start).day == zone.civil(noon).day {
        return start;
    }
    zone.next_change(start).unwrap_or(start)
}

fn session_list_instant(
    name: &str,
    raw: &str,
    zone: &Zone,
) -> Result<Option<String>, HandlerError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() == "2006-01-02".len()
        && let Some(shown) = parse_rfc3339(&format!("{raw}T00:00:00Z"))
    {
        let day = attn_rt::golang::civil_utc(shown);
        let midnight = zone.date(day.year, day.month.into(), day.day.into(), 0, 0);
        return Ok(Some(in_zone(zone, midnight)));
    }
    if let Some(at) = parse_rfc3339(raw) {
        return Ok(Some(rfc3339_in(at, written_offset(raw))));
    }
    Err(usage(format!(
        "{{{name}}} {} is neither a date like 2026-09-05 nor an RFC3339 instant",
        quote(raw)
    ))
    .into())
}

/// Seconds east of UTC, as an instant that Go's time.RFC3339 reads states them.
pub fn written_offset(instant: &str) -> i64 {
    let sign = match instant.rfind(['+', '-']) {
        Some(at) if !instant.ends_with('Z') => at,
        _ => return 0,
    };
    let (hours, minutes) = instant[sign + 1..].split_once(':').unwrap_or_default();
    let number = |text: &str| text.parse::<i64>().unwrap_or_default();
    let seconds = number(hours) * 3_600 + number(minutes) * 60;
    if instant[sign..].starts_with('-') {
        -seconds
    } else {
        seconds
    }
}

#[cfg(test)]
mod tests {
    use attn_rt::files;
    use attn_rt::golang::Civil;

    use super::*;

    const ZONES: [&str; 9] = [
        "UTC",
        "America/New_York",
        "America/Sao_Paulo",
        "America/Havana",
        "Europe/Berlin",
        "Asia/Beirut",
        "Asia/Kolkata",
        "Australia/Lord_Howe",
        "Pacific/Chatham",
    ];
    const HOUR: i64 = 3_600;

    fn date(civil: &Civil) -> (i64, u32, u32) {
        (civil.year, civil.month, civil.day)
    }

    fn starts_day(zone: &Zone, stamp: &str, now: i64, back: i64) {
        let at = zone::unix(parse_rfc3339(stamp).expect("an RFC3339 bound"));
        let today = zone.civil(now);
        let day = |back| {
            let day = i64::from(today.day) - back;
            date(&zone.civil(zone.date(today.year, today.month.into(), day, 12, 0)))
        };
        let shown = (date(&zone.civil(at)), date(&zone.civil(at - 1)));
        let name = &zone.name;
        assert_eq!(
            shown,
            (day(back), day(back + 1)),
            "{stamp} at {now} in {name}"
        );
    }

    #[expect(clippy::disallowed_methods, reason = "a test has a thread of its own")]
    #[test]
    fn session_list_presets_start_on_local_calendar_days() {
        let from = zone::unix(parse_rfc3339("2000-01-01T00:00:00Z").unwrap());
        let to = zone::unix(parse_rfc3339("2040-01-01T00:00:00Z").unwrap());
        for name in ZONES {
            let zone = files::here(|fs| Zone::load(fs, name)).unwrap();
            let changes = std::iter::successors(Some(from), |at| zone.next_change(*at));
            for change in changes.take_while(|at| *at < to) {
                for hours in 0..8 * 24 {
                    let now = change + hours * HOUR;
                    for (preset, back) in [("today", 0), ("yesterday", 1), ("7d", 6), ("30d", 29)] {
                        let args = SessionListArgs {
                            last: preset.into(),
                            ..SessionListArgs::default()
                        };
                        let window = session_list_window(&args, &zone, zone::at(now));
                        let (since, until) = window.unwrap();
                        starts_day(&zone, &since.unwrap(), now, back);
                        assert_eq!(until.is_some(), preset == "yesterday");
                        if let Some(until) = until {
                            starts_day(&zone, &until, now, 0);
                        }
                    }
                }
            }
        }
    }
}
