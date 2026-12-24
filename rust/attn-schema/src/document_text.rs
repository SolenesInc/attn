//! Go's internal/store/document_text.go, as far as the migrations use it: the word index of a collection.

use std::collections::BTreeMap;

use attn_rt::docstore::index_text;
use attn_rt::golang::quote;
use rusqlite::{Connection, params_from_iter};

use crate::documents::CollectionSchema;
use crate::error::{Context, Result};
use crate::go_json::{self, Target};
use crate::scan::{self, Text};

pub(crate) fn create_text_index(conn: &Connection, schema: &CollectionSchema) -> Result<()> {
    let table = &schema.table;
    let mut columns = vec!["id".to_string()];
    for field in &schema.text {
        columns.push(format!("\"f_{}\"", field.replace('"', "\"\"")));
    }
    conn.execute_batch(&format!(
        "CREATE VIRTUAL TABLE {table}_text USING fts4({}, created_at, fields_json, notindexed=id, notindexed=created_at, notindexed=fields_json, tokenize=porter)",
        columns.join(", ")
    ))?;
    let mut statement = conn.prepare(&format!("SELECT id, body, created_at FROM {table}"))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let id = scan::text(row, 0)?;
        let body = scan::optional_text(row, 1)?.unwrap_or_default();
        let created_at = scan::text(row, 2)?;
        insert_text_index(conn, schema, id, &body.0, created_at)?;
    }
    Ok(())
}

fn insert_text_index(
    conn: &Connection,
    schema: &CollectionSchema,
    id: Text,
    body: &[u8],
    created_at: Text,
) -> Result<()> {
    let value = go_json::valid(body)?;
    let members = Target::of("").object(value, "map[string]jsontext.Value")?;
    let object: BTreeMap<String, &[u8]> = members.unwrap_or_default().into_iter().collect();
    let mut args = vec![id.clone()];
    for field in &schema.text {
        let text = match object.get(field) {
            Some(raw) => Target::of("").string(raw).context(|| {
                format!(
                    "store: text field {} in {}/{id} must be a string",
                    quote(field),
                    schema.table
                )
            })?,
            None => None,
        };
        args.push(Text::from(index_text(&text.unwrap_or_default())));
    }
    let strings = schema
        .fields
        .iter()
        .filter(|field| field.r#type == "string");
    let metadata: BTreeMap<String, Vec<u8>> = strings
        .filter_map(|field| {
            let raw = object.get(&field.name)?;
            Some((field.name.clone(), go_json::raw_message(raw)))
        })
        .collect();
    args.extend([created_at, Text(go_json::object(&metadata))]);
    let places = vec!["?"; args.len()].join(",");
    conn.execute(
        &format!("INSERT INTO {}_text VALUES ({places})", schema.table),
        params_from_iter(args),
    )?;
    Ok(())
}
