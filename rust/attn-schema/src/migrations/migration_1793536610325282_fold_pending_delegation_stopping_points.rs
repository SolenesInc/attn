//! Go's internal/store/migration_1793536610325282_fold_pending_delegation_stopping_points.go.

use std::collections::BTreeMap;

use attn_rt::{clock, golang};
use rusqlite::{Connection, params};

use super::migration_1793534250941634_fold_role_stopping_points::{
    fold_stopping_point, raw_fields,
};
use crate::error::{Context, Result};
use crate::go_json::{self, Target};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    fold_operations(tx)?;
    supersede_preferences(tx)
}

fn fold_operations(tx: &Connection) -> Result<()> {
    let mut folded = BTreeMap::new();
    {
        let mut statement = tx.prepare(
            r"SELECT request_id, resolved_preferences FROM delegation_operations WHERE resolved_preferences != ''",
        )?;
        let mut rows = statement.query([])?;
        while let Ok(Some(row)) = rows.next() {
            let (request, raw) = (scan::text(row, 0)?, scan::text(row, 1)?);
            let resolved =
                fold_resolved(&raw).context(|| format!("delegation operation {request}"))?;
            if let Some(resolved) = resolved {
                folded.insert(request, resolved);
            }
        }
    }
    for (request, resolved) in folded {
        tx.execute(
            r"UPDATE delegation_operations SET resolved_preferences = ? WHERE request_id = ?",
            params![resolved, request],
        )?;
    }
    Ok(())
}

fn fold_resolved(raw: &Text) -> Result<Option<Text>> {
    let json = go_json::valid(&raw.0)?;
    let mut resolved = raw_fields(&Target::of(""), json)?.unwrap_or_default();
    Ok(fold_stopping_point(&mut resolved)?.then(|| Text(go_json::object(&resolved))))
}

fn supersede_preferences(tx: &Connection) -> Result<()> {
    let latest = {
        let mut statement = tx.prepare(
            r"SELECT revision, config FROM delegation_preference_revisions ORDER BY revision DESC LIMIT 1",
        )?;
        let mut rows = statement.query([])?;
        rows.next()?
            .map(|row| Ok::<_, crate::Error>((scan::int(row, 0)?, scan::text(row, 1)?)))
            .transpose()?
    };
    let Some((revision, config)) = latest else {
        return Ok(());
    };
    tx.execute(
        r"INSERT INTO delegation_preference_revisions (revision, parent, config, message, created_at) VALUES (?, ?, ?, ?, ?)",
        params![
            revision.wrapping_add(1),
            revision,
            config,
            "Stopping points are now part of each role's instructions",
            golang::sortable(clock::process().wall())
        ],
    )?;
    Ok(())
}
