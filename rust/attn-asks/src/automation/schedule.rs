use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::{Civil, quote, rfc3339};
use serde::{Deserialize, Serialize};

use super::ScheduleSpec;
use super::cron::{self, Schedule};
use super::zone::{Zone, at, unix, weekday};

/// The first of January 2026, from which a cron expression has to find a time.
const VALIDATION_SAMPLE: i64 = 1_767_225_600;

const GIVE_A_TIME_TO_COME: &str = "Give a time that is still to come.";

pub const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleError {
    /// The one-time schedule's time has passed.
    TimePassed(String),
    Invalid(String),
}

impl std::fmt::Display for ScheduleError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (ScheduleError::TimePassed(text) | ScheduleError::Invalid(text)) = self;
        to.write_str(text)
    }
}

impl std::error::Error for ScheduleError {}

impl From<String> for ScheduleError {
    fn from(text: String) -> ScheduleError {
        ScheduleError::Invalid(text)
    }
}

enum Times {
    Cron(Schedule),
    Once(i64),
}

pub struct CompiledSchedule {
    times: Times,
    zone: Zone,
}

pub fn compile_schedule(fs: &Fs, spec: &ScheduleSpec) -> Result<CompiledSchedule, String> {
    let expression = spec.cron.trim();
    match (expression.is_empty(), spec.at.is_empty()) {
        (true, true) => return Err("schedule.cron or schedule.at is required".into()),
        (false, false) => return Err("schedule takes cron or at, not both".into()),
        (true, false) => {
            let zone = load_time_zone(fs, &spec.time_zone)?;
            let once = local_instant(&spec.at, &zone)?;
            return Ok(CompiledSchedule {
                times: Times::Once(once),
                zone,
            });
        }
        (false, true) => {}
    }
    if expression.starts_with("TZ=") || expression.starts_with("CRON_TZ=") {
        return Err(
            "schedule.cron must not embed a TZ=/CRON_TZ= prefix; set schedule.time_zone instead"
                .into(),
        );
    }
    let schedule = cron::parse(expression)
        .map_err(|err| format!("schedule.cron must be a valid cron expression: {err}"))?;
    let zone = load_time_zone(fs, &spec.time_zone)?;
    let utc = Zone::load(fs, "UTC")?;
    if schedule.next(VALIDATION_SAMPLE, &utc).is_none() {
        let expression = quote(expression);
        return Err(format!(
            "schedule.cron {expression} describes a time that never occurs"
        ));
    }
    Ok(CompiledSchedule {
        times: Times::Cron(schedule),
        zone,
    })
}

fn load_time_zone(fs: &Fs, name: &str) -> Result<Zone, String> {
    match name.trim() {
        "" => Err("schedule.time_zone is required".into()),
        name => Zone::load(fs, name)
            .map_err(|err| format!("schedule.time_zone must be an IANA timezone: {err}")),
    }
}

/// Go's 2006-01-02T15:04 as seconds since 1970, read as UTC.
pub fn local_minute(text: &str) -> Option<i64> {
    if text.len() != 16 {
        return None;
    }
    attn_rt::golang::parse_rfc3339(&format!("{text}:00Z")).map(unix)
}

fn local_instant(text: &str, zone: &Zone) -> Result<i64, String> {
    let Some(wall) = local_minute(text) else {
        return Err(format!(
            "schedule.at {} must be a local date and time with no offset, such as 2026-12-23T09:00",
            quote(text)
        ));
    };
    let before = zone.offset(wall - 24 * 3_600);
    let after = zone.offset(wall + 24 * 3_600);
    [before.max(after), before.min(after)]
        .into_iter()
        .map(|offset| wall - offset)
        .find(|instant| (instant + zone.offset(*instant)).div_euclid(60) == wall / 60)
        .ok_or_else(|| {
            let zone = &zone.name;
            format!("schedule.at {text} does not exist in {zone}: the clock skips it")
        })
}

pub fn weekday_and_day(civil: &Civil) -> String {
    let (weekday, month) = short_names(civil);
    format!("{weekday}, {month} {}, {:04}", civil.day, civil.year)
}

fn short_names(civil: &Civil) -> (&'static str, &'static str) {
    let weekday = &WEEKDAYS[weekday(civil) as usize][..3];
    (weekday, MONTHS[civil.month as usize - 1])
}

impl ScheduleSpec {
    pub fn on_home_clock(&self, home_zone: &str) -> ScheduleSpec {
        let mut on_home_clock = self.clone();
        if on_home_clock.time_zone.is_empty() {
            on_home_clock.time_zone = home_zone.into();
        }
        on_home_clock
    }

    pub fn one_time(&self) -> bool {
        !self.at.is_empty()
    }

    pub fn one_time_passed(&self, fs: &Fs, now: SystemTime) -> Result<bool, String> {
        if !self.one_time() {
            return Ok(false);
        }
        let compiled = compile_schedule(fs, self)?;
        Ok(compiled.upcoming(now, 1).is_empty())
    }

    pub fn refuse_passed_one_time(&self, fs: &Fs, now: SystemTime) -> Result<(), ScheduleError> {
        if !self.one_time_passed(fs, now)? {
            return Ok(());
        }
        let zone = load_time_zone(fs, &self.time_zone)?;
        Err(ScheduleError::TimePassed(format!(
            "{} has passed. It is now {}. {GIVE_A_TIME_TO_COME}",
            self.at,
            zone.due_text(now)
        )))
    }
}

impl Zone {
    /// Go's Mon, Jan 2, 2006 15:04 MST.
    pub fn due_text(&self, at: SystemTime) -> String {
        let day = weekday_and_day(&self.civil(unix(at)));
        let zone = self.abbreviation(unix(at));
        format!("{day} {} {zone}", self.clock(at))
    }

    /// Go's Mon, Jan 2 15:04, of whole seconds since 1970.
    pub fn day_and_clock(&self, unix: i64) -> String {
        let civil = self.civil(unix);
        let (weekday, month) = short_names(&civil);
        format!("{weekday}, {month} {} {}", civil.day, self.clock(at(unix)))
    }

    /// The day of an instant in RFC 3339, as 2006-01-02. A text that is none stays as it is.
    pub fn day(&self, instant: &str) -> String {
        let Some(at) = attn_rt::golang::parse_rfc3339(instant) else {
            return instant.into();
        };
        let civil = self.civil(unix(at));
        format!("{:04}-{:02}-{:02}", civil.year, civil.month, civil.day)
    }

    /// Go's 15:04.
    pub fn clock(&self, at: SystemTime) -> String {
        let civil = self.civil(unix(at));
        format!("{:02}:{:02}", civil.hour, civil.minute)
    }
}

impl CompiledSchedule {
    fn next(&self, after: i64) -> Option<i64> {
        match &self.times {
            Times::Cron(schedule) => schedule.next(after, &self.zone),
            Times::Once(once) => Some(*once).filter(|once| after < *once),
        }
    }

    /// Those after the cursor until now, and whether that is all of them.
    pub fn due_instants(
        &self,
        cursor: SystemTime,
        now: SystemTime,
        limit: usize,
    ) -> (Vec<SystemTime>, bool) {
        let mut instants = Vec::new();
        let mut after = unix(cursor);
        while instants.len() < limit {
            match self.next(after) {
                Some(next) if next <= unix(now) => {
                    instants.push(at(next));
                    after = next;
                }
                _ => return (instants, true),
            }
        }
        (instants, false)
    }

    pub fn upcoming(&self, after: SystemTime, most: usize) -> Vec<SystemTime> {
        let times = std::iter::successors(self.next(unix(after)), |&at| self.next(at));
        times.take(most).map(at).collect()
    }

    /// Go's time.RFC3339 in the schedule's time zone.
    pub fn rfc3339(&self, instant: SystemTime) -> String {
        self.zone.rfc3339(instant)
    }

    /// In the schedule's time zone, for a person.
    pub fn due_text(&self, instant: SystemTime) -> String {
        self.zone.due_text(instant)
    }
}

pub fn scheduled_occurrence_key(intended: SystemTime) -> String {
    format!("scheduled:{}", rfc3339(intended))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduledInput {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub guard_output: String,
    pub provider: String,
    pub intended_at: String,
    pub observed_at: String,
}

impl ScheduledInput {
    pub fn new(intended: SystemTime, observed: SystemTime) -> ScheduledInput {
        ScheduledInput {
            guard_output: String::new(),
            provider: "schedule".into(),
            intended_at: rfc3339(intended),
            observed_at: rfc3339(observed),
        }
    }
}
