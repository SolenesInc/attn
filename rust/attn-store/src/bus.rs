//! The rows of the event log that belong to the Garden. The log itself is `attn_rt::bus::log::EventLog` over
//! `Store::database`.

use std::collections::HashSet;
use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::bus::log;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::Store;
use crate::error::{Result, StoreError};
use crate::sql::Sql;

/// For `EventLog::new`: a receipt lives as long as its event.
pub fn trim_garden_receipts(tx: &Transaction) -> rusqlite::Result<()> {
    tx.exec(
        "DELETE FROM garden_seed_event_receipts
		WHERE NOT EXISTS (
			SELECT 1 FROM bus_events WHERE bus_events.seq = garden_seed_event_receipts.event_seq
		)",
        [],
    )?;
    Ok(())
}

/// Go's appendBusEventsWith, for a write that commits its events with its rows.
pub(crate) fn append(tx: &Connection, events: &[Event], now: SystemTime) -> Result<Vec<i64>> {
    Ok(log::append(tx, events, now)?)
}

/// Go's appendFactsForIDs.
#[allow(dead_code)]
pub(crate) fn append_facts_for_ids(
    tx: &Connection,
    fact: &str,
    ids: &[String],
    now: SystemTime,
) -> Result<()> {
    if fact.is_empty() {
        return Ok(());
    }
    let facts: Vec<Event> = ids.iter().map(|id| Event::new(fact, id)).collect();
    append(tx, &facts, now)?;
    Ok(())
}

fn append_one(tx: &Connection, event: &Event, now: SystemTime) -> Result<i64> {
    let event = Event {
        created_at: None,
        ..event.clone()
    };
    Ok(append(tx, &[event], now)?[0])
}

fn append_once(
    tx: &Connection,
    source_kind: &str,
    source_id: &str,
    replaced_source_id: &str,
    event: &Event,
    now: SystemTime,
) -> Result<(i64, bool)> {
    let existing: Option<i64> = tx
        .value(
            "SELECT event_seq FROM garden_seed_event_sources
		WHERE source_kind=? AND source_id=? AND event_name=?",
            params![source_kind, source_id, event.name],
        )
        .optional()?;
    let seq = match existing {
        Some(seq) => seq,
        None => {
            let seq = append_one(tx, event, now)?;
            tx.exec(
                "INSERT INTO garden_seed_event_sources(source_kind, source_id, event_name, event_seq)
		VALUES (?, ?, ?, ?)",
                params![source_kind, source_id, event.name, seq],
            )?;
            seq
        }
    };
    let replaced = replaced_source_id.trim();
    if !replaced.is_empty() && replaced != source_id {
        tx.exec(
            "DELETE FROM garden_seed_event_sources WHERE source_kind=? AND source_id=?",
            params![source_kind, replaced],
        )?;
    }
    Ok((seq, existing.is_none()))
}

fn observe_file(
    tx: &Connection,
    seed: &str,
    checksum: &str,
    seq: i64,
    now: SystemTime,
) -> Result<()> {
    tx.exec(
        "INSERT INTO garden_seed_artifact_observations(seed_id, checksum, event_seq, observed_at)
		VALUES (?, ?, ?, ?)
		ON CONFLICT(seed_id) DO UPDATE SET
			checksum=excluded.checksum,
			event_seq=excluded.event_seq,
			observed_at=excluded.observed_at",
        params![seed, checksum, seq, golang::rfc3339(now)],
    )?;
    Ok(())
}

fn blank(texts: &[&str]) -> bool {
    texts.iter().any(|text| text.trim().is_empty())
}

/// Events that a source causes once. Each answers with the event's seq, and whether it was appended now.
impl Store {
    pub async fn append_bus_event_once(
        &self,
        source_kind: &str,
        source_id: &str,
        event: Event,
        now: SystemTime,
    ) -> Result<(i64, bool)> {
        self.append_bus_event_once_replacing_source(source_kind, source_id, "", event, now)
            .await
    }

    pub async fn append_bus_event_once_replacing_source(
        &self,
        source_kind: &str,
        source_id: &str,
        replaced_source_id: &str,
        event: Event,
        now: SystemTime,
    ) -> Result<(i64, bool)> {
        if blank(&[source_kind, source_id, &event.name]) {
            return Err(StoreError::new(
                "append bus event once: source kind, source id, and event name are required",
            ));
        }
        let [kind, source, replaced] =
            [source_kind, source_id, replaced_source_id].map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let appended = append_once(&tx, &kind, &source, &replaced, &event, now)?;
                tx.commit()?;
                Ok(appended)
            })
            .await
    }

    /// The event says that a seed's file changed. A checksum that was seen last time appends nothing.
    pub async fn append_garden_seed_file_observation(
        &self,
        checksum: &str,
        event: Event,
        now: SystemTime,
    ) -> Result<(i64, bool)> {
        if blank(&[checksum, &event.name, &event.subject]) {
            return Err(StoreError::new(
                "append Garden seed file observation: checksum, event name, and subject are required",
            ));
        }
        let checksum = checksum.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let previous: Option<(String, i64)> = tx
                    .one(
                        "SELECT checksum, event_seq FROM garden_seed_artifact_observations WHERE seed_id=?",
                        [&event.subject],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                if let Some((_, seq)) = previous.filter(|(last, _)| *last == checksum) {
                    return Ok((seq, false));
                }
                let seq = append_one(&tx, &event, now)?;
                observe_file(&tx, &event.subject, &checksum, seq, now)?;
                tx.commit()?;
                Ok((seq, true))
            })
            .await
    }

    pub async fn append_garden_seed_file_transfer_observation(
        &self,
        source_id: &str,
        replaced_source_id: &str,
        checksum: &str,
        event: Event,
        now: SystemTime,
    ) -> Result<(i64, bool)> {
        if blank(&[source_id, checksum, &event.name, &event.subject]) {
            return Err(StoreError::new(
                "append Garden seed file transfer observation: source id, checksum, event name, and subject are required",
            ));
        }
        let [source, replaced, checksum] =
            [source_id, replaced_source_id, checksum].map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let (seq, appended) =
                    append_once(&tx, "artifact_transfer", &source, &replaced, &event, now)?;
                observe_file(&tx, &event.subject, &checksum, seq, now)?;
                tx.commit()?;
                Ok((seq, appended))
            })
            .await
    }

    pub async fn garden_seeds_with_file_observation(&self) -> Result<HashSet<String>> {
        let query = "SELECT DISTINCT seed_id FROM garden_seed_artifact_observations";
        self.0
            .read(move |files| Ok(files.home().column(query, [])?.into_iter().collect()))
            .await
    }
}
