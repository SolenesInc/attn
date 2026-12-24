use attn_rt::golang::civil_utc;
use attn_rt::golang::text::equal_fold;

use super::schedule::{WEEKDAYS, local_minute, weekday_and_day};
use super::zone::at;
use super::{ScheduleSpec, TriggerSpec};
use crate::number::atoi;

impl TriggerSpec {
    /// None for a trigger without a schedule.
    pub fn routine_words(&self) -> Option<String> {
        let schedule = self.schedule.as_ref()?;
        let mut words = schedule.words();
        if !schedule.time_zone.is_empty() {
            words += &format!(", {} time", place_of_zone(&schedule.time_zone));
        }
        if self.catch_up == "skip" {
            words += " · Skip missed runs";
        }
        Some(words)
    }
}

fn place_of_zone(zone: &str) -> String {
    let place = zone.rsplit_once('/').map_or(zone, |(_, place)| place);
    place.replace('_', " ")
}

impl ScheduleSpec {
    pub fn words(&self) -> String {
        if self.one_time() {
            let Some(wall) = local_minute(&self.at) else {
                return format!("Once at {}", self.at);
            };
            let wall = civil_utc(at(wall));
            let day = weekday_and_day(&wall);
            return format!("Once on {day} at {:02}:{:02}", wall.hour, wall.minute);
        }
        let expression = self.cron.trim();
        let fields: Vec<&str> = expression.split_whitespace().collect();
        cron_words(&fields).unwrap_or_else(|| format!("Cron {expression}"))
    }
}

fn cron_words(fields: &[&str]) -> Option<String> {
    let &[minute, hour, month_day, "*", week_days] = fields else {
        return None;
    };
    if month_day != "*" {
        let (day, at) = (cron_number(month_day)?, clock_words(hour, minute)?);
        return (week_days == "*").then(|| format!("Monthly on day {day} at {at}"));
    }
    let days = week_day_words(week_days)?;
    if let Some(at) = clock_words(hour, minute) {
        let days = if days.is_empty() { "Every day" } else { &days };
        return Some(format!("{days} at {at}"));
    }
    let every = interval_words(minute, hour)?;
    Some(match &days[..] {
        "" => every,
        "Weekdays" | "Weekends" => format!("{every}, {}", days.to_lowercase()),
        days => format!("{every}, {days}"),
    })
}

fn cron_number(field: &str) -> Option<i64> {
    atoi(field).ok().filter(|number| *number >= 0)
}

fn clock_words(hour: &str, minute: &str) -> Option<String> {
    let (hour, minute) = (cron_number(hour)?, cron_number(minute)?);
    Some(format!("{hour:02}:{minute:02}"))
}

fn interval_words(minute: &str, hour: &str) -> Option<String> {
    let (hours, step) = match hour.split_once('/') {
        Some((hours, step)) => (hours, Some(step)),
        None => (hour, None),
    };
    let mut window = String::new();
    if hours != "*" {
        let (from, to) = hours.split_once('-')?;
        let (from, to) = (cron_number(from)?, cron_number(to)?);
        window = format!(", {from:02}:00 to {to:02}:59");
    }
    if let Some(at) = cron_number(minute) {
        let each = match step {
            Some(step) => {
                cron_number(step).filter(|&each| !window.is_empty() || divides(each, 24))?
            }
            None => 1,
        };
        return Some(format!(
            "Every {} at :{at:02}{window}",
            counted(each, "hour")
        ));
    }
    let each = match minute {
        "*" => 1,
        _ => cron_number(minute.strip_prefix("*/")?).filter(|&each| divides(each, 60))?,
    };
    let every = format!("Every {}{window}", counted(each, "minute"));
    step.is_none().then_some(every)
}

fn divides(n: i64, whole: i64) -> bool {
    n > 0 && whole % n == 0
}

fn counted(n: i64, unit: &str) -> String {
    match n {
        1 => unit.into(),
        _ => format!("{n} {unit}s"),
    }
}

/// Empty for every day, and None when the field says no more than cron does.
fn week_day_words(field: &str) -> Option<String> {
    if field == "*" {
        return Some(String::new());
    }
    let mut days = Vec::new();
    for part in field.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        days.extend(week_day(first)?..=week_day(last)?);
    }
    days.sort_by_key(|day| (day + 6) % 7);
    days.dedup();
    let names: Vec<String> = days
        .iter()
        .map(|&day| format!("{}s", WEEKDAYS[day]))
        .collect();
    Some(match (&days[..], &names[..]) {
        ([1, 2, 3, 4, 5, 6, 0], _) => String::new(),
        ([1, 2, 3, 4, 5], _) => "Weekdays".into(),
        ([6, 0], _) => "Weekends".into(),
        (_, [only]) => only.clone(),
        (_, [before @ .., last]) => format!("{} and {last}", before.join(", ")),
        (_, []) => return None,
    })
}

fn week_day(field: &str) -> Option<usize> {
    if let Some(number) = cron_number(field) {
        return usize::try_from(number).ok().filter(|day| *day <= 6);
    }
    WEEKDAYS.iter().position(|day| equal_fold(field, &day[..3]))
}
