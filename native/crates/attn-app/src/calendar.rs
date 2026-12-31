use std::cell::Cell;

pub use attn_ui::calendar::HourCycle;
pub(crate) use attn_ui::calendar::{DAY_S, iso, local_day, local_instant, weekday};
use rune::time::LocalTime;

thread_local! {
    static HOUR_CYCLE: Cell<Option<HourCycle>> = const { Cell::new(None) };
}

pub fn use_hour_cycle(cycle: HourCycle) {
    HOUR_CYCLE.set(Some(cycle));
}

pub(crate) fn hour_cycle() -> HourCycle {
    if let Some(cycle) = HOUR_CYCLE.get() {
        return cycle;
    }
    static SYSTEM: std::sync::OnceLock<HourCycle> = std::sync::OnceLock::new();
    *SYSTEM.get_or_init(system_hour_cycle)
}

#[cfg(target_os = "macos")]
fn system_hour_cycle() -> HourCycle {
    use objc2_foundation::{NSDateFormatter, NSLocale, NSString};
    let locale = NSLocale::currentLocale();
    let format = NSDateFormatter::dateFormatFromTemplate_options_locale(
        &NSString::from_str("j"),
        0,
        Some(&*locale),
    );
    match format {
        Some(format) if format.to_string().contains('a') => HourCycle::Twelve,
        _ => HourCycle::TwentyFour,
    }
}

#[cfg(not(target_os = "macos"))]
fn system_hour_cycle() -> HourCycle {
    let locale = unsafe { libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut()) };
    if locale.is_null() {
        return HourCycle::TwentyFour;
    }
    let format = unsafe { std::ffi::CStr::from_ptr(libc::nl_langinfo_l(libc::T_FMT, locale)) }
        .to_string_lossy()
        .into_owned();
    unsafe { libc::freelocale(locale) };
    cycle_of_time_format(&format)
}

#[cfg(any(not(target_os = "macos"), test))]
fn cycle_of_time_format(format: &str) -> HourCycle {
    match ["%r", "%I", "%l", "%p"].iter().any(|d| format.contains(d)) {
        true => HourCycle::Twelve,
        false => HourCycle::TwentyFour,
    }
}

pub(crate) fn date_of_day(day: i64) -> String {
    let t = LocalTime::at_offset(day * DAY_S * 1000, 0);
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}

pub(crate) fn day_of_date(date: &str) -> Option<i64> {
    let b = date.trim().as_bytes();
    let digits = |r: std::ops::Range<usize>| {
        b[r].iter().try_fold(0i64, |n, c| {
            c.is_ascii_digit().then(|| n * 10 + i64::from(c - b'0'))
        })
    };
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let days = days_in_month(year, month)?;
    (1..=days)
        .contains(&day)
        .then(|| days_from_civil(year, month, day))
}

fn days_in_month(year: i64, month: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    Some(match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    })
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub(crate) fn clock(ms: i64) -> String {
    attn_ui::calendar::clock(ms, hour_cycle())
}

pub(crate) fn clock_two_digit(ms: i64) -> String {
    let clock = clock(ms);
    match clock.find(':') {
        Some(1) => format!("0{clock}"),
        _ => clock,
    }
}

pub(crate) fn day_and_clock(ms: i64) -> String {
    let local = LocalTime::at(ms);
    format!("{}/{}, {}", local.month, local.day, clock(ms))
}

/// The clock alone for a time on the day of `now_ms`, and the day with it for any other.
pub(crate) fn clock_or_day(ms: i64, now_ms: i64) -> String {
    let (at, now) = (LocalTime::at(ms), LocalTime::at(now_ms));
    if (at.year, at.month, at.day) == (now.year, now.month, now.day) {
        return clock(ms);
    }
    day_and_clock(ms)
}

pub(crate) const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The clock alone for a time on the day of `now_ms`, the weekday with it in the six days after,
/// and the date with it for any other.
pub(crate) fn clock_or_weekday(ms: i64, now_ms: i64) -> String {
    let day = local_day(ms);
    match day - local_day(now_ms) {
        1..=6 => format!("{} {}", WEEKDAYS[weekday(day) as usize], clock(ms)),
        _ => clock_or_day(ms, now_ms),
    }
}

pub(crate) fn time_of_day(ms: i64) -> String {
    attn_ui::calendar::time_of_day(ms, hour_cycle())
}

pub(crate) fn date_time(ms: i64) -> String {
    let local = LocalTime::at(ms);
    format!(
        "{}/{}/{}, {}",
        local.month,
        local.day,
        local.year,
        time_of_day(ms)
    )
}

pub(crate) fn file_stamp(ms: i64) -> String {
    let t = LocalTime::at_offset(ms, 0);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

pub(crate) fn duration(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as i64;
    let (h, m, s) = (total / 3600, total % 3600 / 60, total % 60);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m {s:02}s"),
        _ => format!("{h}h {m}m"),
    }
}

pub(crate) fn seconds_of_rfc3339(time: &str) -> Option<f64> {
    let (date, rest) = time.split_once('T')?;
    let mut date = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (date.next()??, date.next()??, date.next()??);
    let (clock, offset) = match rest.find(['Z', '+', '-']) {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let mut clock = clock.split(':');
    let h: i64 = clock.next()?.parse().ok()?;
    let min: i64 = clock.next()?.parse().ok()?;
    let sec: f64 = clock.next().unwrap_or("0").parse().ok()?;
    let offset_seconds = match offset.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let (oh, om) = offset[1..].split_once(':')?;
            let seconds = oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60;
            if sign == '+' { seconds } else { -seconds }
        }
        _ => 0,
    };
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + h * 3600 + min * 60 - offset_seconds) as f64 + sec)
}

pub(crate) fn ms_of_rfc3339(time: &str) -> Option<i64> {
    seconds_of_rfc3339(time).map(|s| (s * 1000.0).round() as i64)
}

/// How long ago it was, in its largest unit, such as `3h`.
pub(crate) fn age(then_ms: i64, now_ms: i64) -> String {
    let minutes = (now_ms - then_ms).max(0) / 60_000;
    match minutes {
        0 => "now".into(),
        m if m < 60 => format!("{m}m"),
        m if m < 60 * 24 => format!("{}h", m / 60),
        m => format!("{}d", m / 60 / 24),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_c_library_time_format_names_its_hour_cycle() {
        for (format, cycle) in [
            ("%r", HourCycle::Twelve),
            ("%I:%M:%S %p", HourCycle::Twelve),
            ("%l:%M %p", HourCycle::Twelve),
            ("%T", HourCycle::TwentyFour),
            ("%H:%M:%S", HourCycle::TwentyFour),
            ("%H.%M.%S", HourCycle::TwentyFour),
            ("", HourCycle::TwentyFour),
        ] {
            assert_eq!(cycle_of_time_format(format), cycle, "{format:?}");
        }
    }

    #[test]
    fn a_date_names_its_day_and_a_day_that_does_not_exist_names_none() {
        assert_eq!(day_of_date("1970-01-01"), Some(0));
        assert_eq!(day_of_date("2000-03-01"), Some(11_017));
        assert_eq!(day_of_date("2024-02-29"), Some(19_782));
        for bad in [
            "2023-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-1-01",
            "26-01-01",
            "2026/01/01",
            "",
        ] {
            assert_eq!(day_of_date(bad), None, "{bad}");
        }
    }
}
