use std::sync::Arc;
use std::time::SystemTime;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, params_from_iter};

use crate::db::{Database, DbError, scan};
use crate::{golang, pausepoint};

pub const PRODUCERS_READING: &str = "bus-producers-reading";

pub type Result<T> = std::result::Result<T, DbError>;

#[derive(Debug, Clone, Default)]
pub struct Event {
    pub seq: i64,
    pub name: String,
    pub subject: String,
    pub payload: String,
    pub source: String,
    pub created_at: Option<SystemTime>,
}

impl Event {
    pub fn new(name: &str, subject: &str) -> Event {
        Event {
            name: name.into(),
            subject: subject.into(),
            ..Default::default()
        }
    }

    pub fn with_payload(name: &str, subject: &str, payload: &impl serde::Serialize) -> Event {
        Event {
            payload: golang::json(payload).unwrap_or_default(),
            ..Event::new(name, subject)
        }
    }

    /// An event without a payload decodes to the default.
    pub fn decode<T: serde::de::DeserializeOwned + Default>(&self) -> serde_json::Result<T> {
        if self.payload.is_empty() {
            return Ok(T::default());
        }
        serde_json::from_str(&self.payload)
    }
}

#[derive(Debug, Clone)]
pub struct Consumer {
    pub name: String,
    pub cursor: i64,
    pub filter: String,
    pub enabled: bool,
    pub updated_at: Option<SystemTime>,
}

#[derive(Debug, Clone)]
pub struct ProducerRow {
    pub name: String,
    pub events: i64,
    pub bytes: i64,
    pub subjects: i64,
    pub recent: Vec<i64>,
}

type Trimmed = Box<dyn Fn(&Transaction) -> rusqlite::Result<()> + Send + Sync>;

/// The rows of the event log and of its consumers.
pub struct EventLog {
    db: Arc<Database>,
    trimmed: Arc<Trimmed>,
}

const EVENT_COLUMNS: &str = "seq, name, subject, payload, source, created_at";
const HEAD: &str = "COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'bus_events'), 0)";
const SIZE: &str = "COALESCE(SUM(LENGTH(name) + LENGTH(subject) + LENGTH(payload) + LENGTH(source) + LENGTH(created_at)), 0)";

/// Go's appendBusEventsWith: for a write that commits its events together with its own rows. Announce them after it.
pub fn append(tx: &Connection, events: &[Event], now: SystemTime) -> rusqlite::Result<Vec<i64>> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO bus_events (name, subject, payload, source, created_at) VALUES (?, ?, ?, ?, ?)",
    )?;
    let mut append = |event: &Event| {
        let at = golang::rfc3339(event.created_at.unwrap_or(now));
        insert.execute(params![
            event.name,
            event.subject,
            event.payload,
            event.source,
            at
        ])?;
        Ok(tx.last_insert_rowid())
    };
    events.iter().map(&mut append).collect()
}

/// The seq of the newest event ever appended, which trimming does not lower.
pub fn head(tx: &Connection) -> rusqlite::Result<i64> {
    tx.prepare_cached(&format!("SELECT {HEAD}"))?
        .query_row([], |row| row.get(0))
}

fn event(row: &Row) -> rusqlite::Result<Event> {
    Ok(Event {
        seq: row.get(0)?,
        name: scan(row, 1)?,
        subject: scan(row, 2)?,
        payload: scan(row, 3)?,
        source: scan(row, 4)?,
        created_at: golang::parse_rfc3339(&scan::<String>(row, 5)?),
    })
}

fn consumer(row: &Row) -> rusqlite::Result<Consumer> {
    Ok(Consumer {
        name: scan(row, 0)?,
        cursor: row.get(1)?,
        filter: scan(row, 2)?,
        enabled: row.get::<_, i64>(3)? != 0,
        updated_at: golang::parse_rfc3339(&scan::<String>(row, 4)?),
    })
}

pub(crate) fn placeholders(count: usize) -> String {
    vec!["?"; count].join(",")
}

impl EventLog {
    pub(super) fn database(&self) -> Arc<Database> {
        self.db.clone()
    }

    /// `trimmed` runs in the transaction that trims, for rows of a feature that live as long as their event.
    pub fn new(db: Arc<Database>, trimmed: Trimmed) -> EventLog {
        EventLog {
            db,
            trimmed: Arc::new(trimmed),
        }
    }

    pub async fn append(&self, events: Vec<Event>, now: SystemTime) -> Result<Vec<i64>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        self.db.write(move |tx| Ok(append(tx, &events, now)?)).await
    }

    pub async fn since(&self, cursor: i64, limit: i64) -> Result<Vec<Event>> {
        self.db
            .read(move |tx| {
                let mut rows = tx.prepare_cached(&format!(
                    "SELECT {EVENT_COLUMNS} FROM bus_events WHERE seq > ? ORDER BY seq ASC LIMIT ?"
                ))?;
                Ok(rows
                    .query_map([cursor, limit], event)?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await
    }

    /// The events of a range whose name matches a GLOB pattern.
    pub async fn named_between(
        &self,
        after: i64,
        through: i64,
        pattern: &str,
        limit: i64,
    ) -> Result<Vec<Event>> {
        let pattern = pattern.to_string();
        self.db
            .read(move |tx| {
                let mut rows = tx.prepare_cached(&format!("SELECT {EVENT_COLUMNS} FROM bus_events WHERE seq > ? AND seq <= ? AND name GLOB ? ORDER BY seq ASC LIMIT ?"))?;
                Ok(rows
                    .query_map(params![after, through, pattern, limit], event)?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await
    }

    pub async fn about(
        &self,
        name: &str,
        subjects: Vec<String>,
        after: i64,
        through: i64,
    ) -> Result<Vec<Event>> {
        if subjects.is_empty() {
            return Ok(Vec::new());
        }
        let name = name.to_string();
        self.db
            .read(move |tx| {
                let mut rows = tx.prepare(&format!("SELECT {EVENT_COLUMNS} FROM bus_events WHERE subject IN ({}) AND seq > ? AND seq <= ? AND name = ? ORDER BY seq ASC", placeholders(subjects.len())))?;
                let args = subjects.into_iter().map(Value::from).chain([
                    after.into(),
                    through.into(),
                    name.into(),
                ]);
                Ok(rows
                    .query_map(params_from_iter(args), event)?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await
    }

    pub async fn newest_at(&self) -> Result<Option<SystemTime>> {
        self.db
            .read(|tx| {
                let newest: Option<String> = tx
                    .query_row(
                        "SELECT created_at FROM bus_events ORDER BY seq DESC LIMIT 1",
                        [],
                        |row| scan(row, 0),
                    )
                    .optional()?;
                Ok(newest.and_then(|at| golang::parse_rfc3339(&at)))
            })
            .await
    }

    /// The earliest seq still in the log and the head. An empty log starts one past its head.
    pub async fn bounds(&self) -> Result<(i64, i64)> {
        self.db
            .read(|tx| {
                let sql = format!("SELECT (SELECT MIN(seq) FROM bus_events), {HEAD}");
                let (earliest, head): (Option<i64>, i64) = tx
                    .prepare_cached(&sql)?
                    .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                Ok((earliest.unwrap_or(head + 1), head))
            })
            .await
    }

    pub async fn consumer(&self, name: &str) -> Result<Option<Consumer>> {
        let name = name.to_string();
        self.db
            .read(move |tx| {
                Ok(tx
                    .prepare_cached("SELECT name, cursor, filter, enabled, updated_at FROM bus_consumers WHERE name = ?")?
                    .query_row([name], consumer)
                    .optional()?)
            })
            .await
    }

    /// A consumer that is already there keeps its cursor and its kill switch, and only its filter changes.
    pub async fn save_consumer(&self, saved: Consumer, now: SystemTime) -> Result<()> {
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO bus_consumers (name, cursor, filter, enabled, updated_at) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT(name) DO UPDATE SET filter = excluded.filter, updated_at = excluded.updated_at",
                    params![saved.name, saved.cursor, saved.filter, i64::from(saved.enabled), golang::rfc3339(now)],
                )?;
                Ok(())
            })
            .await
    }

    /// False when the consumer is disabled or gone, and the cursor stays.
    pub async fn set_cursor(&self, name: &str, cursor: i64, now: SystemTime) -> Result<bool> {
        let name = name.to_string();
        self.db
            .write(move |tx| {
                let moved = tx
                    .prepare_cached("UPDATE bus_consumers SET cursor = ?, updated_at = ? WHERE name = ? AND enabled = 1")?
                    .execute(params![cursor, golang::rfc3339(now), name])?;
                Ok(moved > 0)
            })
            .await
    }

    pub async fn set_consumer_enabled(
        &self,
        name: &str,
        enabled: bool,
        now: SystemTime,
    ) -> Result<bool> {
        let name = name.to_string();
        self.db
            .write(move |tx| {
                let flipped = tx.execute(
                    "UPDATE bus_consumers SET enabled = ?, updated_at = ? WHERE name = ?",
                    params![i64::from(enabled), golang::rfc3339(now), name],
                )?;
                Ok(flipped > 0)
            })
            .await
    }

    pub async fn delete_consumer(&self, name: &str) -> Result<()> {
        let name = name.to_string();
        self.db
            .write(move |tx| {
                tx.execute("DELETE FROM bus_consumers WHERE name = ?", [name])?;
                Ok(())
            })
            .await
    }

    pub async fn consumers(&self) -> Result<Vec<Consumer>> {
        self.db
            .read(|tx| {
                let mut rows = tx.prepare_cached(
                    "SELECT name, cursor, filter, enabled, updated_at FROM bus_consumers ORDER BY name ASC",
                )?;
                Ok(rows
                    .query_map([], consumer)?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await
    }

    /// How many events the log holds, and their bytes.
    pub async fn size(&self) -> Result<(i64, i64)> {
        self.db
            .read(|tx| {
                Ok(tx
                    .prepare_cached(&format!("SELECT COUNT(*), {SIZE} FROM bus_events"))?
                    .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?)
            })
            .await
    }

    /// Removes events older than the cutoff that every enabled consumer has read.
    pub async fn trim(&self, cutoff: SystemTime) -> Result<usize> {
        let trimmed = self.trimmed.clone();
        self.db
            .write(move |tx| {
                let removed = tx.execute(
                    "DELETE FROM bus_events WHERE created_at < ? AND seq <= COALESCE((SELECT MIN(c.cursor) FROM bus_consumers c WHERE c.enabled = 1), (SELECT COALESCE(MAX(seq), 0) FROM bus_events))",
                    [golang::rfc3339(cutoff)],
                )?;
                trimmed(tx)?;
                Ok(removed)
            })
            .await
    }

    /// Of the named events up to the floor, keeps only the newest about each subject.
    pub async fn compact(&self, names: &'static [&'static str], floor: i64) -> Result<usize> {
        if names.is_empty() {
            return Ok(0);
        }
        self.db
            .write(move |tx| {
                let holes = placeholders(names.len());
                let named = || names.iter().map(|name| Value::from(name.to_string()));
                let args = named().chain([floor.into()]).chain(named());
                Ok(tx.execute(
                    &format!(
                        "DELETE FROM bus_events WHERE name IN ({holes}) AND seq <= ? AND seq < (
                             SELECT MAX(newer.seq) FROM bus_events AS newer WHERE newer.subject = bus_events.subject AND newer.name IN ({holes}))"
                    ),
                    params_from_iter(args),
                )?)
            })
            .await
    }

    /// Removes the named events up to the floor.
    pub async fn remove_read(&self, names: &'static [&'static str], floor: i64) -> Result<usize> {
        if names.is_empty() {
            return Ok(0);
        }
        self.db
            .write(move |tx| {
                let holes = placeholders(names.len());
                let args = names.iter().map(|name| Value::from(name.to_string()));
                Ok(tx.execute(
                    &format!("DELETE FROM bus_events WHERE name IN ({holes}) AND seq <= ?"),
                    params_from_iter(args.chain([floor.into()])),
                )?)
            })
            .await
    }

    /// Reads the whole log, so it takes no store lock and holds up no write.
    pub async fn producers(&self, cutoffs: Vec<SystemTime>) -> Result<Vec<ProducerRow>> {
        self.db
            .snapshot(move |tx| {
                let recent = ", COALESCE(SUM(created_at >= ?), 0)".repeat(cutoffs.len());
                let mut rows = tx.prepare(&format!("SELECT name, COUNT(*), {SIZE}, COUNT(DISTINCT subject){recent} FROM bus_events GROUP BY name ORDER BY COUNT(*) DESC, name ASC"))?;
                let mut found = rows.query(params_from_iter(cutoffs.iter().map(|at| golang::rfc3339(*at))))?;
                let mut producers = Vec::new();
                let mut next = found.next()?;
                pausepoint::at_blocking(PRODUCERS_READING);
                while let Some(row) = next {
                    producers.push(ProducerRow {
                        name: scan(row, 0)?,
                        events: row.get(1)?,
                        bytes: row.get(2)?,
                        subjects: row.get(3)?,
                        recent: (0..cutoffs.len())
                            .map(|n| row.get(4 + n))
                            .collect::<rusqlite::Result<_>>()?,
                    });
                    next = found.next()?;
                }
                Ok(producers)
            })
            .await
    }

    pub async fn pending_bytes(&self, above: i64) -> Result<i64> {
        self.db
            .read(move |tx| {
                let sql = format!("SELECT {SIZE} FROM bus_events WHERE seq > ?");
                Ok(tx.query_row(&sql, [above], |row| row.get(0))?)
            })
            .await
    }

    /// When the first event at or after a seq was appended.
    pub async fn event_time_at(&self, seq: i64) -> Result<Option<SystemTime>> {
        self.db
            .read(move |tx| {
                let at: Option<String> = tx
                    .prepare_cached(
                        "SELECT created_at FROM bus_events WHERE seq >= ? ORDER BY seq ASC LIMIT 1",
                    )?
                    .query_row([seq], |row| scan(row, 0))
                    .optional()?;
                Ok(at.and_then(|at| golang::parse_rfc3339(&at)))
            })
            .await
    }
}
