//! Times as attn writes them, in the person's own time zone and hour cycle.

use rune::time::LocalTime;

/// Whether the clock counts to 12 twice a day or to 24 once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HourCycle {
    Twelve,
    #[default]
    TwentyFour,
}

/// The clock at `ms`, such as `9:30` or `9:30 AM`.
pub fn clock(ms: i64, cycle: HourCycle) -> String {
    clock_in(&LocalTime::at(ms), cycle, false)
}

/// [`clock`], with its seconds.
pub fn time_of_day(ms: i64, cycle: HourCycle) -> String {
    clock_in(&LocalTime::at(ms), cycle, true)
}

fn clock_in(local: &LocalTime, cycle: HourCycle, seconds: bool) -> String {
    let second = match seconds {
        true => format!(":{:02}", local.second),
        false => String::new(),
    };
    match cycle {
        HourCycle::TwentyFour => format!("{}:{:02}{second}", local.hour, local.minute),
        HourCycle::Twelve => {
            let hour = match local.hour % 12 {
                0 => 12,
                h => h,
            };
            let half = if local.hour < 12 { "AM" } else { "PM" };
            format!("{hour}:{:02}{second} {half}", local.minute)
        }
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The clock for a time on the day of `now_ms`, and the day alone, such as `Mar 1`, for any other.
pub fn clock_or_date(ms: i64, now_ms: i64, cycle: HourCycle) -> String {
    if local_day(ms) == local_day(now_ms) {
        return clock(ms, cycle);
    }
    let at = LocalTime::at(ms);
    let month = MONTHS[(at.month as usize).saturating_sub(1) % 12];
    format!("{month} {}", at.day)
}

pub const DAY_S: i64 = 86_400;

/// The day `ms` is on, counted from 1970-01-01.
pub fn local_day(ms: i64) -> i64 {
    (ms.div_euclid(1000) + i64::from(LocalTime::at(ms).offset)).div_euclid(DAY_S)
}

/// The day of the week of `day`, Sunday as 0.
pub fn weekday(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

/// The time `seconds` into `day`.
pub fn local_instant(day: i64, seconds: i64) -> i64 {
    let local_s = day * DAY_S + seconds;
    let guess = local_s * 1000;
    let first = (local_s - i64::from(LocalTime::at(guess).offset)) * 1000;
    (local_s - i64::from(LocalTime::at(first).offset)) * 1000
}

/// `ms` as RFC 3339 in UTC, to the millisecond.
pub fn iso(ms: i64) -> String {
    let t = LocalTime::at_offset(ms, 0);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second,
        ms.rem_euclid(1000)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_time_reads_as_its_hour_cycle_writes_it() {
        let at = |hour, minute, second| {
            let mut local = LocalTime::at_offset(0, 0);
            (local.hour, local.minute, local.second) = (hour, minute, second);
            local
        };
        for ((hour, minute, second), seconds, twelve, twenty_four) in [
            ((0, 5, 9), false, "12:05 AM", "0:05"),
            ((9, 30, 0), false, "9:30 AM", "9:30"),
            ((12, 0, 0), false, "12:00 PM", "12:00"),
            ((18, 7, 42), true, "6:07:42 PM", "18:07:42"),
            ((23, 59, 59), true, "11:59:59 PM", "23:59:59"),
        ] {
            let local = at(hour, minute, second);
            assert_eq!(clock_in(&local, HourCycle::Twelve, seconds), twelve);
            assert_eq!(
                clock_in(&local, HourCycle::TwentyFour, seconds),
                twenty_four
            );
        }
    }
}
