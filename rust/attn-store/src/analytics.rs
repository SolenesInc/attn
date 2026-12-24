use std::time::SystemTime;

use attn_foundation::setting;
use attn_machine::analytics::{MACHINE_STREAM_LIKE, Record, Stream, hash_subject};
use attn_protocol::AnalyticsBuild;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, Row, ToSql, params};

use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::mirror_store::clear_analytics_outbox;
use crate::sql::Sql;
use crate::store::Store;
use crate::timestamps::parse_store_time;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalyticsRow {
    pub id: i64,
    pub record: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalyticsPage {
    pub rows: Vec<AnalyticsRow>,
    pub waiting: i64,
}

#[derive(Debug, Clone, Default)]
pub struct UnsentAnalytics {
    pub build: AnalyticsBuild,
    pub rows: Vec<AnalyticsRow>,
    pub generation: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalyticsStatus {
    pub records: i64,
    pub bytes: i64,
    pub waiting: i64,
    pub last_sent_at: Option<SystemTime>,
}

/// What marking records sent takes from vents.go: the columns of a vent, and how a row of them reads.
#[derive(Clone, Copy)]
pub struct VentRows<V> {
    pub columns: &'static str,
    pub read: fn(&Row) -> rusqlite::Result<V>,
}

const STALE_ANALYTICS_GENERATION: &str = "these analytics records come from before this home last turned analytics off, cleared its record or forgot its install; the outpost drops them when it next hears from the home";

fn analytics_row(row: &Row) -> rusqlite::Result<AnalyticsRow> {
    Ok(AnalyticsRow {
        id: row.get(0)?,
        record: row.get(1)?,
    })
}

impl Files<'_> {
    pub(crate) fn analytics_generation(&self, home: &str) -> String {
        let secret = self.setting_of(&setting::ANALYTICS_SUBJECT_SECRET.key, home);
        if secret.is_empty() {
            return String::new();
        }
        let cleared = self.setting_of(&setting::ANALYTICS_CLEARED_AT.key, home);
        hash_subject(secret.as_bytes(), &format!("generation/{cleared}"))
    }

    fn hashed_with_current_secret(&self, secret: &[u8], home: &str) -> bool {
        let hex: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
        self.setting_of(&setting::ANALYTICS_SUBJECT_SECRET.key, home) == hex
    }
}

fn analytics_build_id(tx: &Connection, build: &AnalyticsBuild) -> Result<i64> {
    let encoded = golang::json(build)?;
    tx.exec(
        "INSERT INTO analytics_builds (build) VALUES (?) ON CONFLICT(build) DO NOTHING",
        [&encoded],
    )?;
    let query = "SELECT id FROM analytics_builds WHERE build = ?";
    Ok(tx.value(query, [&encoded])?)
}

/// Gives the record the next number of its stream, and returns it.
pub(crate) fn append_stream_record(
    tx: &Connection,
    mut record: Record,
    build: &AnalyticsBuild,
) -> Result<i64> {
    let build_id = analytics_build_id(tx, build)?;
    record.seq = tx.value(
        "INSERT INTO analytics_sequences (stream, seq) VALUES (?, 1) ON CONFLICT(stream) DO UPDATE SET seq = seq + 1 RETURNING seq",
        [&record.stream.0],
    )?;
    let encoded = golang::json(&record)?;
    tx.exec(
        "INSERT INTO analytics_outbox (stream, seq, at, record, build_id) VALUES (?, ?, ?, ?, ?)",
        params![
            record.stream.0,
            record.seq,
            golang::sortable(record.at),
            encoded,
            build_id
        ],
    )?;
    Ok(record.seq)
}

impl Store {
    /// A record hashed with a secret that is no longer the home's is dropped. An empty `home` is this one.
    pub async fn append_analytics_record(
        &self,
        record: Record,
        build: AnalyticsBuild,
        secret: Vec<u8>,
        home: &str,
    ) -> Result<()> {
        let encoded = golang::json(&record)?;
        let home = home.to_string();
        self.0
            .locked(move |files| {
                if !files.hashed_with_current_secret(&secret, &home) {
                    return Ok(());
                }
                let tx = files.begin()?;
                let build_id = analytics_build_id(&tx, &build)?;
                tx.exec(
                    "INSERT INTO analytics_outbox (stream, seq, at, record, build_id) VALUES (?, ?, ?, ?, ?) ON CONFLICT(stream, seq) DO NOTHING",
                    params![record.stream.0, record.seq, golang::sortable(record.at), encoded, build_id],
                )?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// The same for a record that takes the next number of its stream.
    pub async fn append_analytics_stream_record(
        &self,
        record: Record,
        build: AnalyticsBuild,
        secret: Vec<u8>,
        home: &str,
    ) -> Result<()> {
        let home = home.to_string();
        self.0
            .locked(move |files| {
                if !files.hashed_with_current_secret(&secret, &home) {
                    return Ok(());
                }
                let tx = files.begin()?;
                append_stream_record(&tx, record, &build)?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// The oldest records of one build that are not sent. `unrecorded` stands for the build of a record that names none.
    pub async fn unsent_analytics_records(
        &self,
        limit: i64,
        unrecorded: AnalyticsBuild,
        home: &str,
    ) -> Result<UnsentAnalytics> {
        let home = home.to_string();
        self.0
            .read(move |files| {
                let mut unsent = UnsentAnalytics {
                    build: unrecorded,
                    rows: Vec::new(),
                    generation: files.analytics_generation(&home),
                };
                let query = "SELECT o.build_id, b.build FROM analytics_outbox o LEFT JOIN analytics_builds b ON b.id = o.build_id
		WHERE o.sent_at IS NULL ORDER BY o.id LIMIT 1";
                let oldest = files.home().one(query, [], |row| {
                    Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<String>>(1)?))
                });
                let Some((build_id, build)) = oldest.optional()? else {
                    return Ok(unsent);
                };
                if let Some(build) = build {
                    unsent.build = serde_json::from_str(&build).doing(|| {
                        format!("analytics build {}", build_id.unwrap_or_default())
                    })?;
                }
                let query = "SELECT id, record FROM analytics_outbox WHERE sent_at IS NULL AND build_id IS ? ORDER BY id LIMIT ?";
                unsent.rows = files.home().all(query, params![build_id, limit], analytics_row)?;
                Ok(unsent)
            })
            .await
    }

    /// Marks the records sent, and returns the vents that went with them.
    pub async fn mark_analytics_sent<V: Send + 'static>(
        &self,
        records: Vec<Record>,
        at: SystemTime,
        vents: VentRows<V>,
    ) -> Result<Vec<V>> {
        self.0
            .locked(move |files| {
                let sent_at = golang::sortable(at);
                let keys: Vec<(&str, i64)> = records
                    .iter()
                    .map(|record| (record.stream.0.as_str(), record.seq))
                    .collect();
                let keys = golang::json(&keys)?;
                let tx = files.begin()?;
                let query = format!(
                    "UPDATE vents SET sent_at = ? WHERE sent_at IS NULL AND outbox_seq IN (
		SELECT json_extract(value, '$[1]') FROM json_each(?) WHERE json_extract(value, '$[0]') = ?) RETURNING {}",
                    vents.columns
                );
                let sent = tx.all(&query, params![sent_at, keys, Stream::VENT], vents.read)?;
                tx.exec(
                    "UPDATE analytics_outbox SET sent_at = ? WHERE sent_at IS NULL AND (stream, seq) IN (
		SELECT json_extract(value, '$[0]'), json_extract(value, '$[1]') FROM json_each(?))",
                    [&sent_at, &keys],
                )?;
                tx.commit()?;
                Ok(sent)
            })
            .await
    }

    /// Vents stay.
    pub async fn delete_unsent_analytics_records(&self) -> Result<()> {
        self.0
            .locked(|files| {
                let query = "DELETE FROM analytics_outbox WHERE sent_at IS NULL AND stream != ?";
                files.home().exec(query, [Stream::VENT])?;
                Ok(())
            })
            .await
    }

    /// Takes over what an outpost forwards.
    pub async fn import_analytics_records(
        &self,
        build: AnalyticsBuild,
        records: Vec<String>,
        generation: &str,
    ) -> Result<()> {
        let generation = generation.to_string();
        self.0
            .locked(move |files| {
                if generation != files.analytics_generation("") {
                    let stale = Kind::StaleAnalyticsGeneration;
                    return Err(StoreError::of(stale, STALE_ANALYTICS_GENERATION));
                }
                let tx = files.begin()?;
                let build_id = analytics_build_id(&tx, &build)?;
                for encoded in records {
                    let record: Record =
                        serde_json::from_str(&encoded).doing(|| "forwarded analytics record")?;
                    tx.exec(
                        "INSERT INTO analytics_outbox (stream, seq, at, record, build_id) VALUES (?, ?, ?, ?, ?) ON CONFLICT (stream, seq) DO NOTHING",
                        params![record.stream.0, record.seq, golang::sortable(record.at), encoded, build_id],
                    )?;
                }
                Ok(tx.commit()?)
            })
            .await
    }

    /// The newest first. Vents are only the profile's. An empty stream is every stream, and a zero `before_id` the newest.
    pub async fn analytics_records(
        &self,
        profile: &str,
        stream: &str,
        before_id: i64,
        limit: i64,
    ) -> Result<AnalyticsPage> {
        let (profile, stream) = (profile.to_string(), stream.to_string());
        self.0
            .read(move |files| {
                let mut query = "SELECT id, record FROM analytics_outbox WHERE (stream != ? OR seq IN (SELECT outbox_seq FROM vents WHERE profile_id = ?))".to_string();
                let mut args: Vec<&dyn ToSql> = vec![&Stream::VENT, &profile];
                let like = format!("{stream}{MACHINE_STREAM_LIKE}");
                if !stream.is_empty() {
                    query.push_str(" AND (stream = ? OR stream LIKE ? ESCAPE '\\')");
                    args.extend([&stream as &dyn ToSql, &like]);
                }
                if before_id > 0 {
                    query.push_str(" AND id < ?");
                    args.push(&before_id);
                }
                query.push_str(" ORDER BY id DESC LIMIT ?");
                args.push(&limit);
                let rows = files.home().all(&query, args.as_slice(), analytics_row)?;
                let query = "SELECT count(*) FROM analytics_outbox WHERE sent_at IS NULL";
                let waiting = files.home().value(query, [])?;
                Ok(AnalyticsPage { rows, waiting })
            })
            .await
    }

    /// Drops what is older than `before` and sent, and what is older than `unsent_before` either way.
    pub async fn prune_analytics_outbox(
        &self,
        before: SystemTime,
        unsent_before: SystemTime,
    ) -> Result<usize> {
        self.0
            .locked(move |files| {
                let pruned = files.home().exec(
                    "DELETE FROM analytics_outbox WHERE at < ? AND (sent_at IS NOT NULL OR at < ?)",
                    [golang::sortable(before), golang::sortable(unsent_before)],
                )?;
                files.home().exec(
                    "DELETE FROM analytics_builds WHERE id NOT IN (SELECT build_id FROM analytics_outbox WHERE build_id IS NOT NULL)",
                    [],
                )?;
                Ok(pruned)
            })
            .await
    }

    pub async fn analytics_status(&self) -> Result<AnalyticsStatus> {
        self.0
            .read(|files| {
                let query = "SELECT count(*), coalesce(sum(length(record)), 0), count(*) - count(sent_at), max(sent_at) FROM analytics_outbox";
                Ok(files.home().one(query, [], |row| {
                    let last_sent: Option<String> = row.get(3)?;
                    Ok(AnalyticsStatus {
                        records: row.get(0)?,
                        bytes: row.get(1)?,
                        waiting: row.get(2)?,
                        last_sent_at: parse_store_time(&last_sent.unwrap_or_default()),
                    })
                })?)
            })
            .await
    }

    pub async fn clear_analytics_outbox(&self) -> Result<usize> {
        self.0
            .locked(|files| Ok(clear_analytics_outbox(files.home())?))
            .await
    }

    pub async fn database_bytes(&self) -> Result<i64> {
        self.0
            .read(|files| {
                let query =
                    "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()";
                Ok(files.home().value(query, [])?)
            })
            .await
    }

    /// The desktops of every profile that is not deleted.
    pub async fn count_desktops(&self) -> Result<i64> {
        self.0
            .read(|files| {
                let query = "SELECT COUNT(*) FROM desktops WHERE kind = 'desktop' AND profile_id IN (SELECT id FROM profiles WHERE deleted_at = '')";
                Ok(files.home().value(query, [])?)
            })
            .await
    }
}
