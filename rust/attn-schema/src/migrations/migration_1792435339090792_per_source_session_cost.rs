//! Go's internal/store/migration_1792435339090792_per_source_session_cost.go.

use std::collections::BTreeMap;

use attn_rt::gojson::is_default;
use attn_rt::golang;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::error::{Context, Error, Result};
use crate::scan;
use crate::session_cost::{
    Ledger, SessionCostObservation, decode_session_cost_state, no_rows, write_ledger,
};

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
    #[serde(skip_serializing_if = "no_rows", serialize_with = "write_ledger")]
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
        for (source, state) in legacy.sources {
            let kept = Source {
                initialized: true,
                cursor: state.cursor,
                ..Source::default()
            };
            converted.sources.insert(source, kept);
        }
        if !legacy_cursor.is_empty()
            || legacy.usage_unavailable
            || legacy.measurement_incomplete
            || !no_rows(&legacy.ledger)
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
