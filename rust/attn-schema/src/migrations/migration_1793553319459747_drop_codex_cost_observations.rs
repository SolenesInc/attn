//! Go's internal/store/migration_1793553319459747_drop_codex_cost_observations.go.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};

use super::migration_1793534250941634_fold_role_stopping_points::{Fields, raw_fields};
use crate::error::{Context, Result};
use crate::go_json::{self, Target};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let mut records = Vec::new();
    {
        let mut statement = tx.prepare(
            r"SELECT session_id, session_cost_json FROM session_runtime WHERE session_cost_json LIKE '%codex:%'",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            records.push((scan::text(row, 0)?, scan::text(row, 1)?));
        }
    }
    for (id, raw) in records {
        let kept = without_codex_observations(&raw).context(|| format!("session {id} cost"))?;
        let Some(kept) = kept else {
            continue;
        };
        tx.execute(
            r"UPDATE session_runtime SET session_cost_json = ? WHERE session_id = ?",
            params![kept, id],
        )?;
    }
    Ok(())
}

fn without_codex_observations(raw: &Text) -> Result<Option<Text>> {
    let at = Target::of("");
    let mut state = raw_fields(&at, go_json::valid(&raw.0)?)?.unwrap_or_default();
    let mut sources: Option<BTreeMap<String, Option<Fields>>> = None;
    if let Some(encoded) = state.get("sources") {
        let value = go_json::valid(encoded)?;
        if let Some(members) = at.object(value, "map[string]map[string]jsontext.Value")? {
            let decoded = members
                .into_iter()
                .map(|(name, value)| Ok((name.clone(), raw_fields(&at.at(&name), value)?)));
            sources = Some(decoded.collect::<Result<_>>()?);
        }
    }
    let mut changed = false;
    for source in sources.iter_mut().flat_map(BTreeMap::values_mut).flatten() {
        if let Some(encoded) = source.get("observations") {
            let value = go_json::valid(encoded)?;
            let mut observations = raw_fields(&at, value)?.unwrap_or_default();
            let before = observations.len();
            observations.retain(|id, _| !is_codex(id));
            changed |= observations.len() < before;
            let written = go_json::object(&observations);
            set(source, "observations", written, observations.len());
        }
        if let Some(encoded) = source.get("finalized") {
            let value = go_json::valid(encoded)?;
            let mut finalized = at.strings(value)?.unwrap_or_default();
            let before = finalized.len();
            finalized.retain(|id| !is_codex(id));
            changed |= finalized.len() < before;
            let written: Vec<Vec<u8>> = finalized
                .iter()
                .map(|id| go_json::write_string(id).into_bytes())
                .collect();
            set(source, "finalized", go_json::list(&written), written.len());
        }
    }
    if !changed {
        return Ok(None);
    }
    let written: Fields = sources
        .unwrap_or_default()
        .into_iter()
        .map(|(name, source)| {
            let source = source
                .as_ref()
                .map_or_else(|| b"null".to_vec(), go_json::object);
            (name, source)
        })
        .collect();
    set(&mut state, "sources", go_json::object(&written), 1);
    Ok(Some(Text(go_json::object(&state))))
}

fn set(object: &mut Fields, field: &str, written: Vec<u8>, count: usize) {
    if count == 0 {
        object.remove(field);
    } else {
        object.insert(field.to_string(), written);
    }
}

fn is_codex(id: &str) -> bool {
    let id = match id.strip_prefix("native:") {
        Some(native) => native.split_once(':').map_or("", |(_, rest)| rest),
        None => id,
    };
    id.starts_with("codex:")
}
