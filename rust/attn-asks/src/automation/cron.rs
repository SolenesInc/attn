//! github.com/robfig/cron, for the expressions that its ParseStandard takes.

use attn_rt::golang::{parse_duration_nanos, text::to_lower};

use super::zone::{Zone, weekday};
use crate::number::atoi;

pub enum Schedule {
    Fields(Fields),
    /// The seconds between two times.
    Every(i64),
}

pub struct Fields {
    minute: u64,
    hour: u64,
    day: u64,
    month: u64,
    weekday: u64,
}

struct Bounds {
    min: u64,
    max: u64,
    names: &'static [&'static str],
}

const MINUTES: Bounds = Bounds {
    min: 0,
    max: 59,
    names: &[],
};
const HOURS: Bounds = Bounds {
    min: 0,
    max: 23,
    names: &[],
};
const DAYS: Bounds = Bounds {
    min: 1,
    max: 31,
    names: &[],
};
const MONTHS: Bounds = Bounds {
    min: 1,
    max: 12,
    names: &[
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ],
};
const WEEKDAYS: Bounds = Bounds {
    min: 0,
    max: 6,
    names: &["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
};

/// Set for a field that takes every value.
const STAR: u64 = 1 << 63;

pub fn parse(expression: &str) -> Result<Schedule, String> {
    if expression.is_empty() {
        return Err("empty spec string".into());
    }
    if expression.starts_with('@') {
        return descriptor(expression);
    }
    let fields: Vec<&str> = expression.split_whitespace().collect();
    let [minute, hour, day, month, weekday] = fields[..] else {
        return Err(format!(
            "expected exactly 5 fields, found {}: [{}]",
            fields.len(),
            fields.join(" ")
        ));
    };
    Ok(Schedule::Fields(Fields {
        minute: field(minute, &MINUTES)?,
        hour: field(hour, &HOURS)?,
        day: field(day, &DAYS)?,
        month: field(month, &MONTHS)?,
        weekday: field(weekday, &WEEKDAYS)?,
    }))
}

fn descriptor(expression: &str) -> Result<Schedule, String> {
    let all = |bounds: &Bounds| bits(bounds.min, bounds.max, 1) | STAR;
    let yearly = Fields {
        minute: 1,
        hour: 1,
        day: 1 << DAYS.min,
        month: 1 << MONTHS.min,
        weekday: all(&WEEKDAYS),
    };
    let monthly = Fields {
        month: all(&MONTHS),
        ..yearly
    };
    let daily = Fields {
        day: all(&DAYS),
        ..monthly
    };
    Ok(Schedule::Fields(match expression {
        "@yearly" | "@annually" => yearly,
        "@monthly" => monthly,
        "@weekly" => Fields {
            weekday: 1,
            ..daily
        },
        "@daily" | "@midnight" => daily,
        "@hourly" => Fields {
            hour: all(&HOURS),
            ..daily
        },
        _ => {
            let Some(every) = expression.strip_prefix("@every ") else {
                return Err(format!("unrecognized descriptor: {expression}"));
            };
            let every = parse_duration_nanos(every)
                .map_err(|err| format!("failed to parse duration {expression}: {err}"))?;
            return Ok(Schedule::Every((every / 1_000_000_000).max(1)));
        }
    }))
}

fn field(field: &str, bounds: &Bounds) -> Result<u64, String> {
    let ranges = field.split(',').filter(|range| !range.is_empty());
    ranges
        .map(|text| range(text, bounds))
        .try_fold(0, |bits, range| Ok(bits | range?))
}

fn range(text: &str, bounds: &Bounds) -> Result<u64, String> {
    let parts: Vec<&str> = text.split('/').collect();
    let ends: Vec<&str> = parts[0].split('-').collect();
    let mut star = 0;
    let (start, mut end) = match ends[..] {
        ["*" | "?", ..] => {
            star = STAR;
            (bounds.min, bounds.max)
        }
        [only] => {
            let only = number_or_name(only, bounds.names)?;
            (only, only)
        }
        [first, last] => {
            let first = number_or_name(first, bounds.names)?;
            (first, number_or_name(last, bounds.names)?)
        }
        [first, ..] => {
            number_or_name(first, bounds.names)?;
            return Err(format!("too many hyphens: {text}"));
        }
        [] => unreachable!("a split has a first part"),
    };
    let step = match parts[..] {
        [_] => 1,
        [_, step] => {
            let step = number(step)?;
            if ends.len() == 1 {
                end = bounds.max;
            }
            if step > 1 {
                star = 0;
            }
            step
        }
        _ => return Err(format!("too many slashes: {text}")),
    };
    let (min, max) = (bounds.min, bounds.max);
    if start < min {
        return Err(format!(
            "beginning of range ({start}) below minimum ({min}): {text}"
        ));
    }
    if end > max {
        return Err(format!(
            "end of range ({end}) above maximum ({max}): {text}"
        ));
    }
    if start > end {
        return Err(format!(
            "beginning of range ({start}) beyond end of range ({end}): {text}"
        ));
    }
    if step == 0 {
        return Err(format!("step of range should be a positive number: {text}"));
    }
    Ok(bits(start, end, step) | star)
}

fn number_or_name(text: &str, names: &[&str]) -> Result<u64, String> {
    let lower = to_lower(text);
    match names.iter().position(|name| *name == lower) {
        // The months count from 1, and only they have twelve names.
        Some(at) => Ok(at as u64 + u64::from(names.len() == 12)),
        None => number(text),
    }
}

fn number(text: &str) -> Result<u64, String> {
    let number = atoi(text).map_err(|err| format!("failed to parse int from {text}: {err}"))?;
    u64::try_from(number).map_err(|_| format!("negative number ({number}) not allowed: {text}"))
}

fn bits(min: u64, max: u64, step: u64) -> u64 {
    let step = usize::try_from(step).unwrap_or(usize::MAX);
    (min..=max).step_by(step).fold(0, |bits, at| bits | 1 << at)
}

impl Schedule {
    /// The first time after that second, or None when there is none within five years.
    pub fn next(&self, after: i64, zone: &Zone) -> Option<i64> {
        match self {
            Schedule::Fields(fields) => fields.next(after, zone),
            Schedule::Every(seconds) => Some(after + seconds),
        }
    }
}

impl Fields {
    /// robfig's walk as it is, so that a time which the clock skips or shows twice comes out the same.
    fn next(&self, after: i64, zone: &Zone) -> Option<i64> {
        let mut t = after + 1;
        let mut moved = false;
        let last_year = zone.civil(t).year + 5;
        'wrap: loop {
            if zone.civil(t).year > last_year {
                return None;
            }
            loop {
                let c = zone.civil(t);
                if self.month >> c.month & 1 == 1 {
                    break;
                }
                let (mut day, mut hour, mut minute, mut second) = (
                    c.day.into(),
                    c.hour.into(),
                    c.minute.into(),
                    c.second.into(),
                );
                if !moved {
                    moved = true;
                    (day, hour, minute, second) = (1, 0, 0, 0);
                }
                t = zone.date(c.year, i64::from(c.month) + 1, day, hour, minute) + second;
                if zone.civil(t).month == 1 {
                    continue 'wrap;
                }
            }
            loop {
                let (c, from) = (zone.civil(t), t);
                if self.is_day(&c) {
                    break;
                }
                let (mut hour, mut minute, mut second) =
                    (c.hour.into(), c.minute.into(), c.second.into());
                if !moved {
                    moved = true;
                    (hour, minute, second) = (0, 0, 0);
                }
                let (month, day) = (c.month.into(), i64::from(c.day) + 1);
                t = zone.date(c.year, month, day, hour, minute) + second;
                match i64::from(zone.civil(t).hour) {
                    0 => {}
                    hour @ 13.. => t += (24 - hour) * 3_600,
                    hour => t -= hour * 3_600,
                }
                if t == from {
                    t = from + 86_400;
                }
                if zone.civil(t).day == 1 {
                    continue 'wrap;
                }
            }
            loop {
                let c = zone.civil(t);
                if self.hour >> c.hour & 1 == 1 {
                    break;
                }
                if !moved {
                    moved = true;
                    let (month, day) = (c.month.into(), c.day.into());
                    t = zone.date(c.year, month, day, c.hour.into(), 0);
                }
                t += 3_600;
                if zone.civil(t).hour == 0 {
                    continue 'wrap;
                }
            }
            loop {
                let c = zone.civil(t);
                if self.minute >> c.minute & 1 == 1 {
                    break;
                }
                if !moved {
                    moved = true;
                    t -= t.rem_euclid(60);
                }
                t += 60;
                if zone.civil(t).minute == 0 {
                    continue 'wrap;
                }
            }
            while zone.civil(t).second != 0 {
                moved = true;
                t += 1;
                if zone.civil(t).second == 0 {
                    continue 'wrap;
                }
            }
            return Some(t);
        }
    }

    fn is_day(&self, c: &attn_rt::golang::Civil) -> bool {
        let day = self.day >> c.day & 1 == 1;
        let weekday = self.weekday >> weekday(c) & 1 == 1;
        match (self.day | self.weekday) & STAR {
            0 => day || weekday,
            _ => day && weekday,
        }
    }
}
