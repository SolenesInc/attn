use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use attn_rt::files::Fs;
use jiff::ZonedDateTime;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use super::entry::{Entry, Fields, read_entry, read_fields, read_line, truthy};
use super::stats_totals::{SavedTotals, days_from_civil, in_zone, parse_date, read_saved_totals};
use crate::claudesdk::decode_utf8;
use crate::claudesdk::opt::{Float, Raw, is_false, present, zero};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UsageStatsOptions {
    /// Counts only what this entrypoint's Claude Code wrote.
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<String>,
    /// Leaves out what an unreleased Claude Code wrote. The totals that /stats saved still include it, unless a
    /// transcript written since then shows such use.
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub exclude_internal: bool,
    /// Also answers UsageStats.recent.
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub recent: bool,
}

/// Counts of sessions, messages and tokens. Its dates are local days, YYYY-MM-DD, and its numbers JavaScript's, since
/// the totals that /stats saved can hold any.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStats {
    pub total_sessions: Float,
    pub total_messages: Float,
    pub total_days: i64,
    pub active_days: usize,
    pub streaks: UsageStreaks,
    pub daily_activity: Vec<DayActivity>,
    pub daily_model_tokens: Vec<DayTokens>,
    pub longest_session: Option<LongestSession>,
    pub model_usage: BTreeMap<String, ModelUsage>,
    pub peak_activity_day: Option<String>,
    pub peak_activity_hour: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent: Option<RecentUsage>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStreaks {
    pub current_streak: usize,
    pub longest_streak: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayActivity {
    pub date: String,
    pub message_count: Float,
    pub session_count: Float,
    pub tool_call_count: Float,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayTokens {
    pub date: String,
    pub tokens_by_model: BTreeMap<String, Float>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LongestSession {
    pub session_id: String,
    /// In milliseconds.
    pub duration: Float,
    pub message_count: Float,
    pub timestamp: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStatsTokens {
    pub input_tokens: Float,
    pub output_tokens: Float,
    pub cache_read_input_tokens: Float,
    pub cache_creation_input_tokens: Float,
}

/// Has figures besides the tokens that only the totals /stats saved can hold; no transcript adds to them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsage {
    #[serde(flatten)]
    pub tokens: UsageStatsTokens,
    pub web_search_requests: Float,
    #[serde(rename = "costUSD")]
    pub cost_usd: Float,
    pub context_window: Float,
    pub max_output_tokens: Float,
}

/// The last 30 days that saw a session start or a model answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentUsage {
    pub from_date: String,
    pub days: Vec<RecentDay>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentDay {
    pub date: String,
    pub usage_by_model: BTreeMap<String, UsageStatsTokens>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longest_session_ms: Option<Float>,
}

// SDK 0.3.356 counted a message 182 days old and not one of 183 when no totals were saved.
const DAYS_WITHOUT_TOTALS: i64 = 182;
const RECENT_DAYS: i64 = 30;

pub(super) type Millis = i64;

/// The counts behind /stats from the transcripts under a Claude Code config folder and the totals that /stats saved
/// there, for the local days of now. It reads every transcript written since those totals, and without them every one
/// of the last 182 days, so nobody should wait on it: in Go 160,000 lines took 5.1 s, and the SDK 1.8 s.
pub fn read_usage_stats(
    fs: &Fs,
    config_dir: &Path,
    now: &ZonedDateTime,
    o: &UsageStatsOptions,
) -> io::Result<UsageStats> {
    let files = list_transcripts(fs, &config_dir.join("projects"))?;
    let zone = now.time_zone().clone();
    let today = date_text(now.date());
    let scan = |since: Millis| scan_usage(fs, &files, since, &today, &zone, o);
    let saved = match o.entrypoint {
        None => read_saved_totals(fs, &config_dir.join("stats-cache.json"), &zone),
        Some(_) => None,
    };
    let mut since = 0;
    let mut counted = None;
    if let Some(totals) = &saved {
        since = totals.counted_before;
        if local_day(since, &zone) > today {
            since = midnight(now, 0);
        }
        counted = Some(scan(since));
    }
    let (totals, counted) = match (saved, counted) {
        (Some(totals), Some(counted)) if !(o.exclude_internal && counted.internal) => {
            (totals, counted)
        }
        _ => {
            since = midnight(now, -DAYS_WITHOUT_TOTALS);
            (SavedTotals::default(), scan(since))
        }
    };
    let mut stats = totals.plus(&counted, now);
    if o.recent {
        let from = midnight(now, 1 - RECENT_DAYS);
        let from_date = local_day(from, &zone);
        stats.recent = Some(if since > from {
            let recent = scan(from);
            stats.longest_session = longer(stats.longest_session.take(), recent.longest.clone());
            recent.recent(&from_date)
        } else {
            counted.recent(&from_date)
        });
    }
    Ok(stats)
}

pub(super) fn date_text(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

pub(super) fn zoned(at: Millis, zone: &TimeZone) -> ZonedDateTime {
    let at = jiff::Timestamp::from_millisecond(at).unwrap_or(if at < 0 {
        jiff::Timestamp::MIN
    } else {
        jiff::Timestamp::MAX
    });
    at.to_zoned_datetime(zone.clone())
}

fn local_day(at: Millis, zone: &TimeZone) -> String {
    date_text(zoned(at, zone).date())
}

/// The start of a local day: 01:00 where the clock change skips the hour before it.
fn midnight(now: &ZonedDateTime, days: i64) -> Millis {
    let zone = now.time_zone();
    let first = days_from_civil(now.year().into(), now.month().into());
    let day = first + i64::from(now.day()) - 1 + days;
    let at = |hour: i64| in_zone((day * 24 + hour) * 3600, zone) * 1000;
    let start = at(0);
    if zoned(start, zone).day() == zoned(at(12), zone).day() {
        start
    } else {
        at(1)
    }
}

struct TranscriptFile {
    path: PathBuf,
    /// Empty for a subagent's.
    session: String,
    modified: SystemTime,
}

struct Listed {
    name: OsString,
    path: PathBuf,
    kind: std::fs::Metadata,
}

/// A folder's entries in the order of their names, as os.ReadDir gives them, each as the entry itself and not what a
/// link points to.
pub(super) fn read_dir(fs: &Fs, folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = fs.list(folder)?;
    paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    Ok(paths)
}

fn entries(fs: &Fs, paths: Vec<PathBuf>) -> Vec<Listed> {
    paths
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_os_string();
            let kind = fs.symlink_metadata(&path).ok()?;
            Some(Listed { name, path, kind })
        })
        .collect()
}

fn subfolders(listed: &[Listed]) -> Vec<PathBuf> {
    listed
        .iter()
        .filter(|e| e.kind.is_dir())
        .map(|e| e.path.clone())
        .collect()
}

/// Adds the folder's transcripts whose names start with prefix, and returns the folders in it.
fn add(
    fs: &Fs,
    files: &mut Vec<TranscriptFile>,
    folder: &Path,
    prefix: &str,
    session: impl Fn(&str) -> String,
) -> Vec<PathBuf> {
    let listed = entries(fs, read_dir(fs, folder).unwrap_or_default());
    for e in &listed {
        let name = e.name.to_string_lossy();
        if !e.kind.is_file() || !name.starts_with(prefix) || !name.ends_with(".jsonl") {
            continue;
        }
        if let Ok(modified) = e.kind.modified() {
            files.push(TranscriptFile {
                path: e.path.clone(),
                session: session(&name),
                modified,
            });
        }
    }
    subfolders(&listed)
}

/// Each project's sessions and then their subagents. A message that two of them hold counts for the first.
fn list_transcripts(fs: &Fs, projects: &Path) -> io::Result<Vec<TranscriptFile>> {
    let folders = match read_dir(fs, projects) {
        Ok(folders) => entries(fs, folders),
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    let subagent = |_: &str| String::new();
    for project in subfolders(&folders) {
        for session in add(fs, &mut files, &project, "", session_name) {
            let subagents = session.join("subagents");
            for folder in add(fs, &mut files, &subagents, "agent-", subagent) {
                if folder.file_name().is_none_or(|name| name != "workflows") {
                    continue;
                }
                let workflows = entries(fs, read_dir(fs, &folder).unwrap_or_default());
                for workflow in subfolders(&workflows) {
                    add(fs, &mut files, &workflow, "agent-", subagent);
                }
            }
        }
    }
    Ok(files)
}

fn session_name(file: &str) -> String {
    if file == ".jsonl" {
        return file.to_string();
    }
    file.strip_suffix(".jsonl").unwrap_or(file).to_string()
}

/// What the transcripts written since an instant hold.
pub(super) struct UsageScan<'a> {
    since: Millis,
    today: &'a str,
    zone: &'a TimeZone,
    options: &'a UsageStatsOptions,
    /// By message id, or else the line's uuid, the most each count reached.
    answers: HashMap<String, UsageStatsTokens>,
    internal: bool,
    pub(super) sessions: f64,
    pub(super) messages: f64,
    pub(super) activity: BTreeMap<String, (f64, f64)>,
    pub(super) tool_calls: BTreeMap<String, f64>,
    pub(super) usage: BTreeMap<String, BTreeMap<String, UsageStatsTokens>>,
    pub(super) models: BTreeMap<String, UsageStatsTokens>,
    pub(super) hours: BTreeMap<i64, f64>,
    pub(super) longest: Option<LongestSession>,
    longest_by_day: BTreeMap<String, f64>,
}

fn scan_usage<'a>(
    fs: &Fs,
    files: &[TranscriptFile],
    since: Millis,
    today: &'a str,
    zone: &'a TimeZone,
    options: &'a UsageStatsOptions,
) -> UsageScan<'a> {
    let mut s = UsageScan {
        since,
        today,
        zone,
        options,
        answers: HashMap::new(),
        internal: false,
        sessions: 0.0,
        messages: 0.0,
        activity: BTreeMap::new(),
        tool_calls: BTreeMap::new(),
        usage: BTreeMap::new(),
        models: BTreeMap::new(),
        hours: BTreeMap::new(),
        longest: None,
        longest_by_day: BTreeMap::new(),
    };
    for f in files {
        if millis(f.modified) >= since {
            s.file(fs, f);
        }
    }
    s
}

fn millis(at: SystemTime) -> Millis {
    match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => since.as_millis() as Millis,
        Err(before) => -(before.duration().as_nanos().div_ceil(1_000_000) as Millis),
    }
}

/// A line that /stats counts.
#[derive(Clone)]
struct Message {
    entry: Entry,
    timestamp: String,
    at: Millis,
    day: String,
}

impl UsageScan<'_> {
    fn file(&mut self, fs: &Fs, f: &TranscriptFile) {
        let Ok(file) = fs.open(std::fs::OpenOptions::new().read(true), &f.path) else {
            return;
        };
        let main = !f.session.is_empty();
        let mut first_and_last: Option<(Message, Message)> = None;
        let mut messages = 0;
        let mut lines = BufReader::new(file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = lines.read_until(b'\n', &mut line);
            if let Some(m) = self.message(&line)
                && !(main && m.entry.is("isSidechain"))
            {
                let first_day = match &mut first_and_last {
                    Some((first, last)) => {
                        *last = m.clone();
                        first.day.clone()
                    }
                    None => {
                        first_and_last = Some((m.clone(), m.clone()));
                        m.day.clone()
                    }
                };
                messages += 1;
                if first_day.as_str() <= self.today && m.day.as_str() <= self.today {
                    self.count(&m, main);
                }
            }
            if !matches!(read, Ok(1..)) || line.last() != Some(&b'\n') {
                break;
            }
        }
        if let Some((first, last)) = first_and_last
            && main
            && first.day.as_str() <= self.today
        {
            self.session(&f.session, &first, &last, messages);
        }
    }

    fn message(&mut self, line: &[u8]) -> Option<Message> {
        if line.first().is_none_or(|b| *b == 0) {
            return None;
        }
        let entry = read_line(line);
        if !matches!(
            entry.kind.as_str(),
            "user" | "assistant" | "attachment" | "system"
        ) {
            return None;
        }
        let timestamp = entry.str("timestamp").unwrap_or_default();
        let at = parse_date(&timestamp, self.zone)?;
        let day = local_day(at, self.zone);
        if let Some(want) = &self.options.entrypoint
            && entry.str("entrypoint").as_ref() != Some(want)
        {
            return None;
        }
        if entry.str("userType").as_deref() == Some("ant") {
            self.internal = true;
            if self.options.exclude_internal {
                return None;
            }
        }
        Some(Message {
            entry,
            timestamp,
            at,
            day,
        })
    }

    fn covers(&self, m: &Message) -> bool {
        m.at >= self.since
    }

    fn session(&mut self, id: &str, first: &Message, last: &Message, messages: usize) {
        if !self.covers(first) {
            return;
        }
        let duration = (last.at - first.at) as f64;
        self.sessions += 1.0;
        self.activity.entry(first.day.clone()).or_default().1 += 1.0;
        let hour = i64::from(zoned(first.at, self.zone).hour());
        *self.hours.entry(hour).or_default() += 1.0;
        let longest = LongestSession {
            session_id: id.to_string(),
            duration: Float(duration),
            message_count: Float(messages as f64),
            timestamp: first.timestamp.clone(),
        };
        self.longest = longer(self.longest.take(), Some(longest));
        let by_day = self.longest_by_day.entry(first.day.clone()).or_default();
        *by_day = by_day.max(duration);
    }

    fn count(&mut self, m: &Message, main: bool) {
        let body: Fields = if m.entry.kind == "assistant" {
            m.entry
                .fields
                .last("message")
                .and_then(|raw| read_fields(raw.get()))
                .unwrap_or_default()
        } else {
            Fields::default()
        };
        if self.covers(m) {
            *self.tool_calls.entry(m.day.clone()).or_default() += tool_calls(&body);
            if main {
                self.messages += 1.0;
                self.activity.entry(m.day.clone()).or_default().0 += 1.0;
            }
        }
        let usage = body.last("usage");
        let mut model = body.str("model").unwrap_or_default();
        let Some(usage) = usage.filter(|_| truthy(usage) && model != "<synthetic>") else {
            return;
        };
        let mut added = read_tokens(usage);
        let id = body
            .str("id")
            .filter(|id| !id.is_empty())
            .or_else(|| m.entry.str("uuid"))
            .unwrap_or_default();
        if !id.is_empty() {
            let before = self.answers.get(&id).copied().unwrap_or_default();
            let most = added.each(before, javascript_max);
            self.answers.insert(id, most);
            added = most.each(before, |now, before| now - before);
        }
        if !self.covers(m) {
            return;
        }
        if model.is_empty() {
            model = "unknown".to_string();
        }
        if added.sum() <= 0.0 {
            added = UsageStatsTokens::default();
        }
        let total = self.models.entry(model.clone()).or_default();
        *total = total.each(added, plus);
        if added == UsageStatsTokens::default() {
            return;
        }
        let day = self.usage.entry(m.day.clone()).or_default();
        let total = day.entry(model).or_default();
        *total = total.each(added, plus);
    }

    fn recent(&self, from: &str) -> RecentUsage {
        let mut days: BTreeMap<String, RecentDay> = BTreeMap::new();
        for (date, usage) in &self.usage {
            days.insert(
                date.clone(),
                RecentDay {
                    date: date.clone(),
                    usage_by_model: usage.clone(),
                    longest_session_ms: None,
                },
            );
        }
        for (date, longest) in &self.longest_by_day {
            let day = days.entry(date.clone()).or_insert_with(|| RecentDay {
                date: date.clone(),
                ..RecentDay::default()
            });
            day.longest_session_ms = Some(Float(*longest));
        }
        RecentUsage {
            from_date: from.to_string(),
            days: days
                .into_iter()
                .filter(|(date, _)| date.as_str() >= from)
                .map(|(_, day)| day)
                .collect(),
        }
    }
}

pub(super) fn longer(
    a: Option<LongestSession>,
    b: Option<LongestSession>,
) -> Option<LongestSession> {
    match (a, b) {
        (Some(a), Some(b)) if b.duration.0 > a.duration.0 => Some(b),
        (None, b) => b,
        (a, _) => a,
    }
}

fn tool_calls(body: &Fields) -> f64 {
    let content: Vec<Raw> = body
        .last("content")
        .and_then(|raw| {
            serde_json::from_str::<Option<Vec<Raw>>>(raw.get())
                .ok()
                .flatten()
        })
        .unwrap_or_default();
    content
        .iter()
        .filter(|block| read_entry(decode_utf8(block.get().as_bytes())).kind == "tool_use")
        .count() as f64
}

fn read_tokens(raw: &Raw) -> UsageStatsTokens {
    let usage = read_fields(raw.get()).unwrap_or_default();
    UsageStatsTokens {
        input_tokens: Float(usage.number("input_tokens")),
        output_tokens: Float(usage.number("output_tokens")),
        cache_read_input_tokens: Float(usage.number("cache_read_input_tokens")),
        cache_creation_input_tokens: Float(usage.number("cache_creation_input_tokens")),
    }
}

/// Go's math.Max: a NaN wins, and +0 is more than -0.
fn javascript_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a > b || a == b && b.is_sign_negative() {
        a
    } else {
        b
    }
}

pub(super) fn plus(a: f64, b: f64) -> f64 {
    a + b
}

impl UsageStatsTokens {
    pub(super) fn each(self, o: UsageStatsTokens, f: impl Fn(f64, f64) -> f64) -> UsageStatsTokens {
        let both = |a: Float, b: Float| Float(f(a.0, b.0));
        UsageStatsTokens {
            input_tokens: both(self.input_tokens, o.input_tokens),
            output_tokens: both(self.output_tokens, o.output_tokens),
            cache_read_input_tokens: both(self.cache_read_input_tokens, o.cache_read_input_tokens),
            cache_creation_input_tokens: both(
                self.cache_creation_input_tokens,
                o.cache_creation_input_tokens,
            ),
        }
    }

    pub(super) fn sum(self) -> f64 {
        self.input_tokens.0
            + self.output_tokens.0
            + self.cache_read_input_tokens.0
            + self.cache_creation_input_tokens.0
    }
}
