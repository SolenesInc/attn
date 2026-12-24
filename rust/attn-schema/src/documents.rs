//! Go's internal/store/documents.go, as far as the migrations use it: the collections that a database declares.

use std::collections::HashMap;

use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;
use rusqlite::Connection;
use serde::Serialize;

use crate::error::{Context, Error, Result};
use crate::go_json::{self, Target};
use crate::scan;

/// Go's docstore.FieldSpec.
#[derive(Clone, Default, Serialize)]
pub(crate) struct FieldSpec {
    pub name: String,
    pub r#type: String,
}

pub(crate) struct CollectionSchema {
    pub table: String,
    pub fields: Vec<FieldSpec>,
    pub text: Vec<String>,
}

pub(crate) fn table_name(id: i64) -> String {
    format!("doc_{id}")
}

pub(crate) fn collection_id(
    conn: &Connection,
    namespace: &str,
    collection: &str,
) -> Result<Option<i64>> {
    scan::first_row(
        conn,
        "SELECT id FROM document_collections WHERE namespace = ? AND collection = ?",
        [namespace, collection],
        |row| scan::int64(row, 0),
    )
}

pub(crate) fn collection_table(
    conn: &Connection,
    namespace: &str,
    collection: &str,
) -> Result<Option<String>> {
    Ok(collection_id(conn, namespace, collection)?.map(table_name))
}

pub(crate) fn read_collection(
    conn: &Connection,
    namespace: &str,
    collection: &str,
) -> Result<Option<CollectionSchema>> {
    let declared = scan::first_row(
        conn,
        "SELECT id, fields_json FROM document_collections WHERE namespace = ? AND collection = ?",
        [namespace, collection],
        |row| Ok((scan::int64(row, 0)?, scan::text(row, 1)?)),
    )
    .context(|| format!("store: reading {namespace}/{collection}"))?;
    let Some((id, fields)) = declared else {
        return Ok(None);
    };
    Ok(Some(CollectionSchema {
        table: table_name(id),
        fields: decode_fields(&fields.0)
            .context(|| format!("store: decoding fields for {namespace}/{collection}"))?,
        text: Vec::new(),
    }))
}

pub(crate) fn read_collection_with_text(
    conn: &Connection,
    namespace: &str,
    collection: &str,
) -> Result<Option<CollectionSchema>> {
    let Some(mut schema) = read_collection(conn, namespace, collection)? else {
        return Ok(None);
    };
    let mut statement = conn.prepare(
        "SELECT text_json FROM document_collections WHERE namespace = ? AND collection = ?",
    )?;
    let mut rows = statement.query([namespace, collection])?;
    let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let text = scan::text(row, 0)?;
    let value = go_json::valid(&text.0)?;
    schema.text = Target::of("").strings(value)?.unwrap_or_default();
    Ok(Some(schema))
}

pub(crate) fn decode_fields(json: &[u8]) -> Result<Vec<FieldSpec>> {
    let value = go_json::valid(json)?;
    let at = Target::of("");
    let items = at.list(value, "[]docstore.FieldSpec")?.unwrap_or_default();
    let specs = items.into_iter().enumerate().map(|(index, item)| {
        let at = at.at(index);
        let mut spec = FieldSpec::default();
        let members = at.object(item, "docstore.FieldSpec")?;
        for (name, value) in members.unwrap_or_default() {
            let at = at.at(&name);
            if equal_fold(&name, "name") {
                if let Some(read) = at.string(value)? {
                    spec.name = read;
                }
            } else if equal_fold(&name, "type")
                && let Some(read) = at.named_string(value, "docstore.FieldType")?
            {
                spec.r#type = read;
            }
        }
        Ok(spec)
    });
    specs.collect()
}

fn validate_table_name(name: &str) -> Result<()> {
    let minted = name.strip_prefix("doc_").is_some_and(|id| {
        !id.starts_with('0') && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
    });
    if minted {
        return Ok(());
    }
    Err(Error::new(format!(
        "docstore: {} is not a minted table name",
        quote(name)
    )))
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn field_column(field: &str) -> String {
    format!("f_{field}")
}

fn column_affinity(kind: &str) -> &'static str {
    match kind {
        "number" => "NUMERIC",
        "bool" => "INTEGER",
        _ => "TEXT",
    }
}

fn generated_column_definition(field: &FieldSpec) -> String {
    format!(
        "{} {} GENERATED ALWAYS AS (json_extract(body, '$.{}')) VIRTUAL",
        quote_ident(&field_column(&field.name)),
        column_affinity(&field.r#type),
        field.name
    )
}

pub(crate) fn alter_collection_table(
    conn: &Connection,
    table: &str,
    before: &[FieldSpec],
    after: &[FieldSpec],
) -> Result<()> {
    validate_table_name(table)?;
    let by_name = |fields: &[FieldSpec]| {
        fields
            .iter()
            .map(|field| (field.name.clone(), field.r#type.clone()))
            .collect::<HashMap<_, _>>()
    };
    let (old, want) = (by_name(before), by_name(after));
    for field in before {
        if want.get(&field.name) != Some(&field.r#type) {
            drop_field_column(conn, table, field)?;
        }
    }
    for field in after {
        if old.get(&field.name) != Some(&field.r#type) {
            add_field_column(conn, table, field)?;
        }
    }
    Ok(())
}

fn add_field_column(conn: &Connection, table: &str, field: &FieldSpec) -> Result<()> {
    let definition = generated_column_definition(field);
    conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {definition}"))?;
    create_field_index(conn, table, &field_column(&field.name))
}

fn drop_field_column(conn: &Connection, table: &str, field: &FieldSpec) -> Result<()> {
    let column = field_column(&field.name);
    let index = quote_ident(&field_index_name(table, &column));
    conn.execute_batch(&format!("DROP INDEX IF EXISTS {index}"))?;
    let column = quote_ident(&column);
    conn.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {column}"))?;
    Ok(())
}

fn create_field_index(conn: &Connection, table: &str, column: &str) -> Result<()> {
    let index = quote_ident(&field_index_name(table, column));
    let column = quote_ident(column);
    conn.execute_batch(&format!("CREATE INDEX {index} ON {table} ({column}, id)"))?;
    Ok(())
}

fn field_index_name(table: &str, column: &str) -> String {
    format!("{table}_{column}")
}
