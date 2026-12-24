//! Go's internal/store/migration_1794152733866139_move_seed_bodies_out_of_seed_documents.go.

use attn_rt::clock;
use attn_rt::docstore::create_collection_table;
use attn_rt::golang::{self, text::equal_fold};
use rusqlite::{Connection, params};

use crate::document_text::create_text_index;
use crate::documents::{CollectionSchema, read_collection_with_text, table_name};
use crate::error::{Context, Result};
use crate::go_json::{self, Target};
use crate::scan;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(mut seeds) = read_collection_with_text(tx, "core/garden", "seeds")? else {
        return Ok(());
    };
    let seed_table = seeds.table.clone();
    let mut moving = Vec::new();
    {
        let mut statement = tx.prepare(&format!(
            "SELECT id, body, created_at, updated_at FROM {seed_table}"
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            moving.push((
                scan::text(row, 0)?,
                scan::text(row, 1)?,
                scan::text(row, 2)?,
                scan::text(row, 3)?,
            ));
        }
    }

    let now = golang::sortable(clock::process().wall());
    let (namespace, collection) = ("core/garden", "seed_bodies");
    tx.execute(
        r#"INSERT INTO document_collections (namespace, collection, fields_json, text_json, updated_at) VALUES (?, ?, 'null', '["body"]', ?)"#,
        params![namespace, collection, now],
    )?;
    let body_table = table_name(tx.last_insert_rowid());
    create_collection_table(tx, &body_table, &[])?;
    for (id, body, created_at, updated_at) in moving {
        let body = seed_body(&body.0).context(|| format!("seed {id}"))?;
        let document = format!("{{\"body\":{}}}", go_json::write_string(&body));
        tx.execute(
            &format!(
                "INSERT INTO {body_table} (id, body, created_at, updated_at) VALUES (?, ?, ?, ?)"
            ),
            params![id, document, created_at, updated_at],
        )?;
    }
    let bodies = CollectionSchema {
        table: body_table,
        fields: Vec::new(),
        text: vec!["body".to_string()],
    };
    create_text_index(tx, &bodies)?;

    tx.execute_batch(&format!(
        "UPDATE {seed_table} SET body = json_remove(body, '$.body')"
    ))?;
    if !seeds.text.is_empty() {
        tx.execute_batch(&format!("DROP TABLE {seed_table}_text"))?;
    }
    seeds.text = vec!["title".to_string()];
    create_text_index(tx, &seeds)?;
    tx.execute(
        r#"UPDATE document_collections SET text_json = '["title"]', updated_at = ? WHERE namespace = 'core/garden' AND collection = 'seeds'"#,
        [now],
    )?;
    Ok(())
}

fn seed_body(json: &[u8]) -> Result<String> {
    let value = go_json::valid(json)?;
    let at = Target::of("");
    let members = at.object(value, r#"struct { Body string "json:\"body\"" }"#)?;
    let mut body = String::new();
    for (name, value) in members.unwrap_or_default() {
        if equal_fold(&name, "body")
            && let Some(read) = at.at(&name).string(value)?
        {
            body = read;
        }
    }
    Ok(body)
}
