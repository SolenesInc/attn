//! What migrations 139 and 165 need of Go's internal/store/documents.go.

use std::collections::HashMap;

use attn_rt::golang::quote;
use rusqlite::Connection;

use super::go_json::{self, Kind, Value};
use super::{int64, query_row};
use crate::error::{Error, Result};
use crate::scan;

#[derive(Clone, Default, serde::Serialize)]
pub struct FieldSpec {
    pub name: String,
    pub r#type: String,
}

pub struct Collection {
    pub fields: Vec<FieldSpec>,
    pub table: String,
}

pub fn table_name(id: i64) -> String {
    format!("doc_{id}")
}

fn text(
    value: &Value<'_>,
    path: &str,
    wanted: &str,
    into: &mut String,
) -> std::result::Result<(), String> {
    if matches!(value.kind, Kind::Null) {
        return Ok(());
    }
    *into = value.string().ok_or_else(|| {
        let word = value.word();
        format!("json: cannot unmarshal {word} into Go struct field {path} of type {wanted}")
    })?;
    Ok(())
}

fn field_spec(value: &Value<'_>, at: usize) -> std::result::Result<FieldSpec, String> {
    let mut spec = FieldSpec::default();
    match &value.kind {
        Kind::Null => {}
        Kind::Object(members) => {
            for (name, value) in members {
                if attn_rt::golang::text::equal_fold(name, "name") {
                    text(value, &format!(".{at}.name"), "string", &mut spec.name)?;
                } else if attn_rt::golang::text::equal_fold(name, "type") {
                    let path = format!(".{at}.type");
                    text(value, &path, "docstore.FieldType", &mut spec.r#type)?;
                }
            }
        }
        _ => {
            let word = value.word();
            return Err(format!(
                "json: cannot unmarshal {word} into .{at} of type docstore.FieldSpec"
            ));
        }
    }
    Ok(spec)
}

fn field_specs(json: &[u8]) -> std::result::Result<Vec<FieldSpec>, String> {
    let value = go_json::parse(json)?;
    match &value.kind {
        Kind::Null => Ok(Vec::new()),
        Kind::Array(items) => items
            .iter()
            .enumerate()
            .map(|(at, item)| field_spec(item, at))
            .collect(),
        _ => Err(format!(
            "json: cannot unmarshal {} into Go value of type []docstore.FieldSpec",
            value.word()
        )),
    }
}

pub fn read_collection(
    conn: &Connection,
    namespace: &str,
    collection: &str,
) -> Result<Option<Collection>> {
    let found = query_row(
        conn,
        "SELECT id, fields_json FROM document_collections WHERE namespace = ? AND collection = ?",
        [namespace, collection],
        |row| Ok((int64(row, 0)?, scan::text(row, 1)?)),
    )
    .map_err(|err| err.context(format_args!("store: reading {namespace}/{collection}")))?;
    let Some((id, fields)) = found else {
        return Ok(None);
    };
    let fields = field_specs(&fields.0).map_err(|err| {
        Error::new(format!(
            "store: decoding fields for {namespace}/{collection}: {err}"
        ))
    })?;
    Ok(Some(Collection {
        fields,
        table: table_name(id),
    }))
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

pub fn alter_collection_table(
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
