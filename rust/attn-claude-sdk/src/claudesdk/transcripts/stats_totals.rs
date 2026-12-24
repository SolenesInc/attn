use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use attn_rt::files::Fs;
use attn_rt::golang;
use jiff::ZonedDateTime;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use regex::Regex;

use super::entry::{Fields, read_fields};
use super::stats::{
    DayActivity, DayTokens, LongestSession, Millis, ModelUsage, UsageScan, UsageStats,
    UsageStatsTokens, UsageStreaks, date_text, longer, plus,
};
use crate::claudesdk::opt::{Float, Raw};

/// What /stats counted and saved: every day up to one, whose transcripts may be gone since.
#[derive(Default)]
pub(super) struct SavedTotals {
    pub(super) counted_before: Millis,
    sessions: f64,
    messages: f64,
    activity: BTreeMap<String, DayActivity>,
    tokens: BTreeMap<String, DayTokens>,
    models: BTreeMap<String, ModelUsage>,
    hours: BTreeMap<i64, f64>,
    longest: Option<LongestSession>,
}

// SDK 0.3.356 took a file of version 1 to 5 with token counts of version 6, and ignored one of any other. The CLI
// 2.1.356 writes 5 and 6.
const OLDEST_TOTALS: f64 = 1.0;
const NEWEST_TOTALS: f64 = 5.0;
const TOTALS_TOKENS_VERSION: f64 = 6.0;

// How far the instant where the counting stopped can be from the UTC midnight after the last day, as SDK 0.3.356 took
// it: the time zones reach from UTC+14 to UTC-12.
const EARLIEST_MIDNIGHT: Millis = -14 * 60 * 60 * 1000;
const LATEST_MIDNIGHT: Millis = 12 * 60 * 60 * 1000;

/// The file /stats keeps. One that it could not have written holds no totals.
pub(super) fn read_saved_totals(fs: &Fs, path: &Path, zone: &TimeZone) -> Option<SavedTotals> {
    let data = fs.read(path).ok()?;
    let file = read_fields(&golang::tolerant_text(&data))?;
    let version = file.number("version");
    let tokens_version = file.number("dailyModelTokensVersion");
    let activity = list(&file, "dailyActivity")?;
    let tokens = list(&file, "dailyModelTokens")?;
    let sessions = file.finite("totalSessions")?;
    let messages = file.finite("totalMessages")?;
    if !(OLDEST_TOTALS..=NEWEST_TOTALS).contains(&version)
        || tokens_version != TOTALS_TOKENS_VERSION
    {
        return None;
    }
    let mut t = SavedTotals {
        sessions,
        messages,
        ..SavedTotals::default()
    };
    for day in activity {
        if let Some(date) = date(&day, "date") {
            t.activity.insert(
                date.clone(),
                DayActivity {
                    date,
                    message_count: Float(day.number("messageCount")),
                    session_count: Float(day.number("sessionCount")),
                    tool_call_count: Float(day.number("toolCallCount")),
                },
            );
        }
    }
    for day in tokens {
        if let Some(date) = date(&day, "date") {
            let models = object(&day, "tokensByModel");
            let tokens_by_model = models
                .0
                .iter()
                .map(|(model, _)| (model.clone(), Float(models.number(model))))
                .collect();
            t.tokens.insert(
                date.clone(),
                DayTokens {
                    date,
                    tokens_by_model,
                },
            );
        }
    }
    t.counted_before = t.end(&file, zone)?;
    for (model, raw) in object(&file, "modelUsage").0 {
        let u = fields(&raw);
        t.models.insert(
            model,
            ModelUsage {
                tokens: UsageStatsTokens {
                    input_tokens: Float(u.number("inputTokens")),
                    output_tokens: Float(u.number("outputTokens")),
                    cache_read_input_tokens: Float(u.number("cacheReadInputTokens")),
                    cache_creation_input_tokens: Float(u.number("cacheCreationInputTokens")),
                },
                web_search_requests: Float(u.number("webSearchRequests")),
                cost_usd: Float(u.number("costUSD")),
                context_window: Float(u.number("contextWindow")),
                max_output_tokens: Float(u.number("maxOutputTokens")),
            },
        );
    }
    let hours = object(&file, "hourCounts");
    for (key, _) in &hours.0 {
        if let Ok(hour) = key.parse::<i64>()
            && hour >= 0
            && hour.to_string() == *key
        {
            t.hours.insert(hour, hours.number(key));
        }
    }
    if let Some(raw) = file.last("longestSession")
        && raw.get().starts_with('{')
    {
        let s = fields(raw);
        let timestamp = s
            .str("timestamp")
            .filter(|at| !at.is_empty() && parse_date(at, zone).is_some());
        t.longest = Some(LongestSession {
            session_id: s.str("sessionId").unwrap_or_default(),
            duration: Float(s.number("duration")),
            message_count: Float(s.number("messageCount")),
            timestamp: timestamp.unwrap_or_default(),
        });
    }
    Some(t)
}

fn fields(raw: &Raw) -> Fields {
    read_fields(raw.get()).unwrap_or_default()
}

fn object(f: &Fields, key: &str) -> Fields {
    f.last(key).map(fields).unwrap_or_default()
}

fn list(f: &Fields, key: &str) -> Option<Vec<Fields>> {
    let elements: Option<Vec<Raw>> = serde_json::from_str(f.last(key)?.get()).ok()?;
    Some(elements?.iter().map(fields).collect())
}

fn date(f: &Fields, key: &str) -> Option<String> {
    f.str(key).filter(|date| day(date).is_some())
}

/// A date written as Go's time.DateOnly reads it.
fn day(text: &str) -> Option<Date> {
    static DATE_ONLY: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new("^([0-9]{4})-([0-9]{2})-([0-9]{2})$").ok());
    let parts = DATE_ONLY.as_ref()?.captures(text)?;
    Date::new(
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
        parts[3].parse().ok()?,
    )
    .ok()
}

fn utc_millis(date: Date) -> Millis {
    date.to_zoned_datetime(TimeZone::UTC)
        .map_or(0, |at| at.timestamp().as_millisecond())
}

impl SavedTotals {
    /// The instant the totals reach: where the counting stopped, or else the UTC midnight after their last day.
    fn end(&self, file: &Fields, zone: &TimeZone) -> Option<Millis> {
        let computed = date(file, "lastComputedDate");
        let last = match &computed {
            Some(date) => date.clone(),
            None => self
                .activity
                .keys()
                .chain(self.tokens.keys())
                .max()?
                .clone(),
        };
        let midnight = day(&last).map_or(0, utc_millis) + 24 * 60 * 60 * 1000;
        let stopped = file.str("countedBefore").unwrap_or_default();
        match parse_date(&stopped, zone) {
            Some(at)
                if computed.is_some()
                    && at >= midnight + EARLIEST_MIDNIGHT
                    && at <= midnight + LATEST_MIDNIGHT =>
            {
                Some(at)
            }
            _ => Some(midnight),
        }
    }

    /// The totals with what was counted since.
    pub(super) fn plus(&self, s: &UsageScan<'_>, now: &ZonedDateTime) -> UsageStats {
        let mut activity = self.activity.clone();
        let mut tokens = self.tokens.clone();
        let mut models = self.models.clone();
        let mut hourly = self.hours.clone();
        for (date, (messages, sessions)) in &s.activity {
            let a = activity.entry(date.clone()).or_default();
            let tool_calls = s.tool_calls.get(date).copied().unwrap_or_default();
            *a = DayActivity {
                date: date.clone(),
                message_count: Float(a.message_count.0 + messages),
                session_count: Float(a.session_count.0 + sessions),
                tool_call_count: Float(a.tool_call_count.0 + tool_calls),
            };
        }
        for (date, usage) in &s.usage {
            let day = tokens.entry(date.clone()).or_default();
            day.date = date.clone();
            for (model, added) in usage {
                let total = day.tokens_by_model.entry(model.clone()).or_default();
                total.0 += added.sum();
            }
        }
        for (model, added) in &s.models {
            let m = models.entry(model.clone()).or_default();
            m.tokens = m.tokens.each(*added, plus);
        }
        // Of two equal hours the first is the peak, a saved one before a new one.
        let mut hours: Vec<i64> = self.hours.keys().copied().collect();
        for (hour, count) in &s.hours {
            if !self.hours.contains_key(hour) {
                hours.push(*hour);
            }
            *hourly.entry(*hour).or_default() += count;
        }
        let daily_activity: Vec<DayActivity> = activity.values().cloned().collect();
        let mut stats = UsageStats {
            total_sessions: Float(self.sessions + s.sessions),
            total_messages: Float(self.messages + s.messages),
            active_days: activity.len(),
            streaks: streaks(activity.keys().cloned().collect(), now),
            daily_model_tokens: tokens.into_values().collect(),
            model_usage: models,
            longest_session: longer(self.longest.clone(), s.longest.clone()),
            ..UsageStats::default()
        };
        if let (Some(first), Some(last)) = (daily_activity.first(), daily_activity.last()) {
            stats.total_days = days_apart(&first.date, &last.date) + 1;
        }
        let messages = |day: &DayActivity| day.message_count.0;
        stats.peak_activity_day =
            first_greatest(&daily_activity, messages).map(|day| day.date.clone());
        stats.peak_activity_hour =
            first_greatest(&hours, |hour| hourly.get(hour).copied().unwrap_or_default()).copied();
        stats.daily_activity = daily_activity;
        stats
    }
}

/// slices.MaxFunc with cmp.Compare, where a NaN is less than any number.
fn first_greatest<T>(items: &[T], value: impl Fn(&T) -> f64) -> Option<&T> {
    let mut best: Option<&T> = None;
    for item in items {
        let more = best.is_none_or(|best| {
            let (new, old) = (value(item), value(best));
            new > old || old.is_nan() && !new.is_nan()
        });
        if more {
            best = Some(item);
        }
    }
    best
}

fn days_apart(from: &str, to: &str) -> i64 {
    match (day(from), day(to)) {
        (Some(a), Some(b)) => (utc_millis(b) - utc_millis(a)) / (24 * 60 * 60 * 1000),
        _ => 0,
    }
}

/// Days in a row with activity. The current streak goes on until a whole day has passed without any.
fn streaks(dates: BTreeSet<String>, now: &ZonedDateTime) -> UsageStreaks {
    let mut s = UsageStreaks::default();
    let mut run = 0;
    let mut before: Option<&String> = None;
    let today = date_text(now.date());
    for date in &dates {
        if before.is_none_or(|before| days_apart(before, date) != 1) {
            run = 0;
        }
        run += 1;
        before = Some(date);
        s.longest_streak = s.longest_streak.max(run);
        if matches!(days_apart(date, &today), 0 | 1) {
            s.current_streak = run;
        }
    }
    s
}

/// The date forms that ECMAScript defines. One with a time and no offset is in zone.
pub(super) fn parse_date(text: &str, zone: &TimeZone) -> Option<Millis> {
    static ISO_DATE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            "^([0-9]{4}|[+-][0-9]{6})(?:-([0-9]{2})(?:-([0-9]{2}))?)?(?:T([0-9]{2}):([0-9]{2})(?::([0-9]{2})(?:\\.([0-9]+))?)?(Z|([+-])([0-9]{2}):([0-9]{2}))?)?$",
        )
        .ok()
    });
    let p = ISO_DATE.as_ref()?.captures(text)?;
    let part = |i: usize, missing: i64| {
        p.get(i)
            .map_or(missing, |m| m.as_str().parse().unwrap_or(0))
    };
    let (year, month, day) = (part(1, 0), part(2, 1), part(3, 1));
    let (hour, minute, second) = (part(4, 0), part(5, 0), part(6, 0));
    let millisecond: i64 = p.get(7).map_or(0, |fraction| {
        format!("{}00", fraction.as_str())[..3].parse().unwrap_or(0)
    });
    let midnight = hour == 24 && minute == 0 && second == 0 && millisecond == 0;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23 && !midnight
        || minute > 59
        || second > 59
    {
        return None;
    }
    let (hours, minutes) = (part(10, 0), part(11, 0));
    if hours > 23 || minutes > 59 {
        return None;
    }
    // Go's time.Date takes a day past the end of its month, and hour 24, into what follows.
    let days = days_from_civil(year, month) + day - 1;
    let local = ((days * 24 + hour) * 60 + minute) * 60 + second;
    let offset = p.get(8).map_or("", |m| m.as_str());
    let seconds = if p.get(4).is_none() || offset == "Z" {
        local
    } else if offset.is_empty() {
        in_zone(local, zone)
    } else {
        let east = (hours * 60 + minutes) * 60;
        if p.get(9).is_some_and(|sign| sign.as_str() == "-") {
            local + east
        } else {
            local - east
        }
    };
    Some(seconds * 1000 + millisecond)
}

/// The days from 1970-01-01 to the first of a month, in the proleptic Gregorian calendar.
pub(super) fn days_from_civil(year: i64, month: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The instant a wall clock reading names in zone, chosen as Go's time.Date chooses it around a clock change.
pub(super) fn in_zone(local: i64, zone: &TimeZone) -> i64 {
    let offset_at = |seconds: i64| {
        let at = jiff::Timestamp::from_second(seconds).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        i64::from(zone.to_offset(at).seconds())
    };
    let guess = offset_at(local);
    let instant = local - guess;
    let settled = offset_at(instant);
    local - settled
}
