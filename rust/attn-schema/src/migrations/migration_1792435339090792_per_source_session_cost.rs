//! Go's internal/store/migration_1792435339090792_per_source_session_cost.go.

use std::collections::BTreeMap;

use attn_rt::gojson::is_default;
use attn_rt::golang;
use attn_transcript::sessioncost::Usage;
use rusqlite::{Connection, params};
use serde::{Serialize, Serializer};

use crate::error::{Context, Error, Result};
use crate::scan;
use crate::session_cost::{Ledger, SessionCostObservation, decode_session_cost_state};

#[derive(Default, Serialize)]
struct Source {
    #[serde(skip_serializing_if = "is_default")]
    initialized: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    cursor: String,
    #[serde(skip_serializing_if = "is_default")]
    usage_unavailable: bool,
    #[serde(skip_serializing_if = "is_default")]
    measurement_incomplete: bool,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        serialize_with = "ledger_rows"
    )]
    ledger: Ledger,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    observations: BTreeMap<String, SessionCostObservation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    finalized: Vec<String>,
}

#[derive(Serialize)]
struct State {
    #[serde(skip_serializing_if = "is_default")]
    initialized: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    sources: BTreeMap<String, Source>,
}

fn ledger_rows<S: Serializer>(ledger: &Ledger, to: S) -> std::result::Result<S::Ok, S::Error> {
    let mut rows: Vec<(String, &Usage)> = ledger
        .iter()
        .map(|(key, usage)| (key.to_string(), usage))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    to.collect_map(rows)
}

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let mut records = Vec::new();
    {
        let mut statement =
            tx.prepare(r"SELECT id,session_cost_json FROM sessions WHERE session_cost_json<>''")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            records.push((scan::text(row, 0)?, scan::text(row, 1)?));
        }
    }
    for (id, raw) in records {
        let legacy =
            decode_session_cost_state(&raw.0).context(|| format!("session {id} cost migration"))?;
        let mut converted = State {
            initialized: legacy.initialized,
            sources: BTreeMap::new(),
        };
        let legacy_cursor = match legacy.initialized && legacy.sources.is_empty() {
            true => legacy.cursor,
            false => String::new(),
        };
        for (source, cursor) in legacy.sources {
            let kept = Source {
                initialized: true,
                cursor,
                ..Source::default()
            };
            converted.sources.insert(source, kept);
        }
        if !legacy_cursor.is_empty()
            || legacy.usage_unavailable
            || legacy.measurement_incomplete
            || !legacy.ledger.is_empty()
            || !legacy.observations.is_empty()
            || !legacy.finalized.is_empty()
        {
            let kept = Source {
                initialized: legacy.initialized,
                cursor: legacy_cursor,
                usage_unavailable: legacy.usage_unavailable,
                measurement_incomplete: legacy.measurement_incomplete,
                ledger: legacy.ledger,
                observations: legacy.observations,
                finalized: legacy.finalized,
            };
            converted.sources.insert("_legacy".to_string(), kept);
        }
        let encoded = golang::json(&converted)
            .map_err(|err| Error::new(format!("encode migrated session {id} cost: {err}")))?;
        tx.execute(
            r"UPDATE sessions SET session_cost_json=? WHERE id=?",
            params![encoded, id],
        )?;
    }
    Ok(())
}
