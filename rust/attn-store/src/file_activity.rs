use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use attn_protocol::SessionID;
use attn_rt::golang::{self, parse_rfc3339, rfc3339_local};
use rusqlite::{OptionalExtension, params};

use crate::error::Result;
use crate::files::Files;
use crate::session_files::SessionFileUse;
use crate::sql::Sql;
use crate::store::Store;

pub const FILE_ACTIVITY_OPENED: &str = "opened";
pub const FILE_ACTIVITY_EDITED: &str = "edited";

const EDITED_WEIGHT: f64 = 0.6;
const USE_HALF_LIFE: Duration = Duration::from_hours(48);
const FRESH_HALF_LIFE: Duration = Duration::from_mins(30);
const FRESH_BOOST: f64 = 5.0;

/// A file that someone opened or an agent edited.
#[derive(Debug, Clone)]
pub struct FileActivity {
    pub profile_id: String,
    pub host: String,
    pub path: String,
    pub source: String,
    pub session_id: SessionID,
    pub at: SystemTime,
}

fn source_weight(source: &str) -> f64 {
    match source {
        FILE_ACTIVITY_EDITED => EDITED_WEIGHT,
        _ => 1.0,
    }
}

/// How much of a use is left from `then` to `now`: all of it when `then` is later.
pub(crate) fn halved(now: SystemTime, then: SystemTime, half_life: Duration) -> f64 {
    let age = now.duration_since(then).unwrap_or_default();
    exp2(-age.as_secs_f64() / half_life.as_secs_f64())
}

/// Go's math.Exp2 for what is not above zero. A score is stored, and the last digit of the system's exp2 differs.
#[expect(
    clippy::excessive_precision,
    reason = "matches Go math.Exp2 constant precision"
)]
fn exp2(x: f64) -> f64 {
    const LN2_HIGH: f64 = 6.93147180369123816490e-01;
    const LN2_LOW: f64 = 1.90821492927058770002e-10;
    const P: [f64; 5] = [
        1.66666666666666657415e-01,
        -2.77777777770155933842e-03,
        6.61375632143793436117e-05,
        -1.65339022054652515390e-06,
        4.13813679705723846039e-08,
    ];
    if x < -1.0740e+03 {
        return 0.0;
    }
    let whole = (x - 0.5).trunc().min(0.0);
    let rest = x - whole;
    let (high, low) = (rest * LN2_HIGH, -rest * LN2_LOW);
    let r = high - low;
    let t = r * r;
    let c = r - t * (P[0] + t * (P[1] + t * (P[2] + t * (P[3] + t * P[4]))));
    let y = 1.0 - ((low - (r * c) / (2.0 - c)) - high);
    let half = whole as i32 / 2;
    y * 2f64.powi(half) * 2f64.powi(whole as i32 - half)
}

struct Ranked {
    file: attn_protocol::FileActivity,
    host: String,
    used: f64,
    latest: Option<SystemTime>,
}

impl Ranked {
    fn score(&self, now: SystemTime) -> f64 {
        let fresh = |at| FRESH_BOOST * halved(now, at, FRESH_HALF_LIFE);
        self.used.ln_1p() + self.latest.map_or(0.0, fresh)
    }
}

fn in_order((a, a_score): &(Ranked, f64), (b, b_score): &(Ranked, f64)) -> Ordering {
    b_score
        .total_cmp(a_score)
        .then_with(|| b.latest.cmp(&a.latest))
        .then_with(|| a.file.path.cmp(&b.file.path))
        .then_with(|| a.host.cmp(&b.host))
}

impl Files<'_> {
    fn record_file_activity(&self, activity: &FileActivity, only_newer: bool) -> Result<()> {
        let FileActivity {
            profile_id,
            host,
            path,
            source,
            session_id,
            at,
        } = activity;
        if source == FILE_ACTIVITY_EDITED && !session_id.is_empty() {
            let edited = std::slice::from_ref(path);
            self.record_session_files(
                session_id.as_str(),
                host,
                edited,
                SessionFileUse::Edited,
                *at,
            )?;
        }
        let mut at = parse_rfc3339(&golang::rfc3339(*at)).unwrap_or(*at);
        let mut session = Some(session_id.as_str()).filter(|id| !id.is_empty());
        let mut score = 1.0;
        let stored: Option<(f64, String)> = self.home().one(
            "SELECT use_score, last_at FROM file_activity WHERE profile_id = ? AND host = ? AND path = ? AND source = ?",
            [profile_id, host, path, source],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        if let Some((stored, last)) = stored {
            let last = parse_rfc3339(&last).unwrap_or(at);
            if only_newer && at <= last {
                return Ok(());
            }
            if at < last {
                score = stored + halved(last, at, USE_HALF_LIFE);
                (at, session) = (last, None);
            } else {
                score = stored * halved(at, last, USE_HALF_LIFE) + 1.0;
            }
        }
        self.exec_log(
            self.home(),
            "INSERT INTO file_activity (profile_id, host, path, source, session_id, last_at, count, use_score)
		VALUES (?, ?, ?, ?, ?, ?, 1, ?)
		ON CONFLICT(profile_id, host, path, source) DO UPDATE SET
			session_id = COALESCE(excluded.session_id, session_id),
			last_at = excluded.last_at,
			count = count + 1,
			use_score = excluded.use_score",
            params![profile_id, host, path, source, session, rfc3339_local(at), score],
        );
        Ok(())
    }

    fn recent_files(&self, profile: &str) -> Result<Vec<attn_protocol::FileActivity>> {
        let rows = self.home().readable(
            "SELECT host, path, source, session_id, last_at, count, use_score FROM file_activity WHERE profile_id = ?",
            [profile],
            |row| {
                let file = attn_protocol::FileActivity {
                    path: row.get(1)?,
                    source: row.get(2)?,
                    session_id: row.optional_scalar(3)?,
                    last_at: row.get(4)?,
                    count: row.get(5)?,
                    host: None,
                };
                Ok((row.get::<String>(0)?, file, row.get::<f64>(6)?))
            },
        )?;
        let now = self.store.clock.wall();
        let mut merged: Vec<Ranked> = Vec::new();
        let mut places: HashMap<(String, String), usize> = HashMap::new();
        for (host, mut file, score) in rows {
            file.host = Some(self.wire_host(host.clone())).filter(|host| !host.is_empty());
            let latest = parse_rfc3339(&file.last_at);
            let left = |at| source_weight(&file.source) * score * halved(now, at, USE_HALF_LIFE);
            let used: f64 = latest.map_or(0.0, left);
            let key = (host.clone(), file.path.clone());
            let Some(place) = places.get(&key) else {
                places.insert(key, merged.len());
                merged.push(Ranked {
                    file,
                    host,
                    used,
                    latest,
                });
                continue;
            };
            let known = &mut merged[*place];
            known.used += used;
            known.file.count += file.count;
            let opened_with_it = latest == known.latest && file.source == FILE_ACTIVITY_OPENED;
            if latest > known.latest || opened_with_it {
                known.latest = latest;
                known.file.last_at = file.last_at;
                known.file.source = file.source;
                known.file.session_id = file.session_id;
            }
        }
        let scored = merged.into_iter().map(|ranked| {
            let score = ranked.score(now);
            (ranked, score)
        });
        let mut scored: Vec<(Ranked, f64)> = scored.collect();
        scored.sort_by(in_order);
        Ok(scored.into_iter().map(|(ranked, _)| ranked.file).collect())
    }
}

impl Store {
    pub(crate) async fn record_file_activity(&self, activity: FileActivity) {
        self.save_file_activity(activity, false).await;
    }

    /// `record_file_activity` for what may have been recorded already: only what is newer than the last one counts.
    pub(crate) async fn catch_up_file_activity(&self, activity: FileActivity) {
        self.save_file_activity(activity, true).await;
    }

    async fn save_file_activity(&self, activity: FileActivity, only_newer: bool) {
        let needed = [&activity.profile_id, &activity.path, &activity.source];
        if needed.iter().any(|text| text.is_empty()) {
            return;
        }
        let record = move |files: &mut Files| files.record_file_activity(&activity, only_newer);
        self.0
            .or_log("read file activity", self.0.locked(record).await);
    }

    /// The profile's files, the most used and the freshest first.
    pub(crate) async fn recent_files(&self, profile: &str) -> Vec<attn_protocol::FileActivity> {
        if profile.is_empty() {
            return Vec::new();
        }
        let profile = profile.to_string();
        let read = self.0.read(move |files| files.recent_files(&profile));
        read.await.unwrap_or_default()
    }

    pub(crate) async fn delete_file_activity(&self, profile: &str, host: &str, paths: Vec<String>) {
        if profile.is_empty() || paths.is_empty() {
            return;
        }
        let (profile, host) = (profile.to_string(), host.to_string());
        let delete = move |files: &mut Files| {
            let query = "DELETE FROM file_activity WHERE profile_id = ? AND host = ? AND path IN (SELECT value FROM json_each(?))";
            let of = [profile, host, golang::json(&paths)?];
            files.exec_log(files.home(), query, of);
            Ok(())
        };
        self.0.or_log("exec error", self.0.locked(delete).await);
    }
}
