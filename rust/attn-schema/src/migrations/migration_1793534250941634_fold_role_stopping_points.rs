//! Go's internal/store/migration_1793534250941634_fold_role_stopping_points.go.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};

use crate::error::{Context, Result};
use crate::go_json::{self, Target};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let mut folded = BTreeMap::new();
    {
        let mut statement =
            tx.prepare(r"SELECT revision, config FROM delegation_preference_revisions")?;
        let mut rows = statement.query([])?;
        while let Ok(Some(row)) = rows.next() {
            let (revision, raw) = (scan::int(row, 0)?, scan::text(row, 1)?);
            let config = fold_role_stopping_points(&raw)
                .context(|| format!("delegation preferences revision {revision}"))?;
            if let Some(config) = config {
                folded.insert(revision, config);
            }
        }
    }
    for (revision, config) in folded {
        tx.execute(
            r"UPDATE delegation_preference_revisions SET config = ? WHERE revision = ?",
            params![config, revision],
        )?;
    }
    Ok(())
}

/// Go's `map[string]json.RawMessage`, each value written as Go writes it back.
pub(super) type Fields = BTreeMap<String, Vec<u8>>;

/// Decodes into a `map[string]json.RawMessage`: nothing for a null.
pub(super) fn raw_fields(at: &Target, json: &[u8]) -> Result<Option<Fields>> {
    let members = at.object(json, "map[string]jsontext.Value")?;
    Ok(members.map(|members| {
        members
            .into_iter()
            .map(|(name, value)| (name, go_json::raw_message(value)))
            .collect()
    }))
}

/// Takes the stopping point out, and puts a non-blank one at the end of the instructions.
pub(super) fn fold_stopping_point(fields: &mut Fields) -> Result<bool> {
    let at = Target::of("");
    let Some(stopping) = fields.remove("stopping_point") else {
        return Ok(false);
    };
    let point = at.string(&stopping)?.unwrap_or_default();
    if point.trim().is_empty() {
        return Ok(true);
    }
    let instructions = match fields.get("instructions") {
        Some(instructions) => at.string(instructions)?.unwrap_or_default(),
        None => String::new(),
    };
    let instructions = format!(
        "{}\n\nStopping point: {}",
        instructions.trim(),
        point.trim()
    );
    let written = go_json::write_string(instructions.trim());
    fields.insert("instructions".to_string(), written.into_bytes());
    Ok(true)
}

fn fold_role_stopping_points(raw: &Text) -> Result<Option<Text>> {
    let at = Target::of("");
    let mut config = raw_fields(&at, go_json::valid(&raw.0)?)?.unwrap_or_default();
    let mut roles = Vec::new();
    if let Some(json) = config.get("roles") {
        let value = go_json::valid(json)?;
        let items = at.list(value, "[]map[string]jsontext.Value")?;
        for (index, item) in items.unwrap_or_default().into_iter().enumerate() {
            roles.push(raw_fields(&at.at(index), item)?);
        }
    }
    let mut changed = false;
    for role in roles.iter_mut().flatten() {
        changed |= fold_stopping_point(role)?;
    }
    if !changed {
        return Ok(None);
    }
    let roles: Vec<Vec<u8>> = roles
        .iter()
        .map(|role| {
            role.as_ref()
                .map_or_else(|| b"null".to_vec(), go_json::object)
        })
        .collect();
    config.insert("roles".to_string(), go_json::list(&roles));
    Ok(Some(Text(go_json::object(&config))))
}
