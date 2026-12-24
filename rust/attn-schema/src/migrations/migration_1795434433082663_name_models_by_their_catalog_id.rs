//! Go's internal/store/migration_1795434433082663_name_models_by_their_catalog_id.go.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, params};

use crate::error::{Context, Error, Result};
use crate::go_json_late::{self as go_json, Id, Json, Numbers};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    rewrite_json_column(
        tx,
        r#"SELECT revision, config FROM delegation_preference_revisions"#,
        r#"UPDATE delegation_preference_revisions SET config = ? WHERE revision = ?"#,
        |doc| {
            let config = doc.root();
            for role in items(doc, doc.get(config, "roles")) {
                for choice in items(doc, doc.get(role, "choices")) {
                    name_model_by_catalog_id(doc, doc.get(choice, "selection"));
                }
            }
            let fallback = doc.get(config, "fallback");
            let selection = fallback.and_then(|fallback| doc.get(fallback, "selection"));
            name_model_by_catalog_id(doc, selection);
            written(doc, config)
        },
    )
    .context(|| "delegation preference revisions".to_string())?;
    rewrite_json_column(
        tx,
        r#"SELECT request_id, resolved_preferences FROM delegation_operations WHERE resolved_preferences != ''"#,
        r#"UPDATE delegation_operations SET resolved_preferences = ? WHERE request_id = ?"#,
        |doc| {
            let root = doc.root();
            name_model_by_catalog_id(doc, doc.get(root, "selection"));
            written(doc, root)
        },
    )
    .context(|| "delegation operations".to_string())?;
    rewrite_json_column(
        tx,
        r#"SELECT copied_from, value FROM settings WHERE key = 'model_tier_overrides' AND TRIM(COALESCE(value, '')) != ''"#,
        r#"UPDATE settings SET value = ? WHERE key = 'model_tier_overrides' AND copied_from = ?"#,
        |doc| {
            let mut kept = Vec::new();
            let mut seen = HashSet::new();
            for entry in items(doc, Some(doc.root())) {
                name_model_by_catalog_id(doc, Some(entry));
                let named = |name| doc.str_at(entry, name).unwrap_or_default().to_string();
                if seen.insert((named("harness"), named("model"))) {
                    kept.push(written(doc, entry));
                }
            }
            format!("[{}]", kept.join(","))
        },
    )
    .context(|| "model_tier_overrides".to_string())
}

fn rewrite_json_column(
    tx: &Connection,
    query: &str,
    update: &str,
    rewrite: impl Fn(&mut Json<'_>) -> String,
) -> Result<()> {
    let rows = scan::rows_before_an_error(tx, query, |row| {
        let key = scan::text(row, 0)?;
        let raw = scan::text(row, 1)?;
        let mut doc =
            go_json::unmarshal_any(&raw.0).map_err(|err| Error::new(format!("{key}: {err}")))?;
        Ok((key, rewrite(&mut doc)))
    })?;
    let rewritten: BTreeMap<Text, String> = rows.into_iter().collect();
    for (key, value) in rewritten {
        tx.execute(update, params![value, key])?;
    }
    Ok(())
}

fn written(doc: &Json<'_>, id: Id) -> String {
    let mut out = String::new();
    doc.write(id, Numbers::Float, true, &mut out);
    out
}

fn items(doc: &Json<'_>, id: Option<Id>) -> Vec<Id> {
    id.map(|id| doc.items(id).to_vec()).unwrap_or_default()
}

fn name_model_by_catalog_id(doc: &mut Json<'_>, selection: Option<Id>) {
    let Some(selection) = selection else {
        return;
    };
    let named = |name| doc.str_at(selection, name).unwrap_or_default().to_string();
    let (provider, model) = (named("provider"), named("model"));
    doc.remove(selection, "provider");
    if !provider.is_empty() && !model.is_empty() && !model.starts_with(&format!("{provider}/")) {
        doc.set_string(selection, "model", format!("{provider}/{model}"));
    }
}
