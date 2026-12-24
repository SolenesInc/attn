//! Go's internal/store/documents.go, as far as the migrations use it: the collections that a database declares.

use attn_rt::golang::text::equal_fold;
use rusqlite::Connection;

use crate::error::{Context, Result};
use crate::go_json::{self, Target};
use crate::scan;

/// Go's docstore.FieldSpec.
#[derive(Default)]
pub(crate) struct FieldSpec {
    pub name: String,
    pub kind: String,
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
    let mut statement =
        conn.prepare("SELECT id FROM document_collections WHERE namespace = ? AND collection = ?")?;
    let mut rows = statement.query([namespace, collection])?;
    rows.next()?.map(|row| scan::int(row, 0)).transpose()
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
    let declared = || -> Result<Option<(i64, scan::Text)>> {
        let mut statement = conn.prepare(
            "SELECT id, fields_json FROM document_collections WHERE namespace = ? AND collection = ?",
        )?;
        let mut rows = statement.query([namespace, collection])?;
        rows.next()?
            .map(|row| Ok((scan::int(row, 0)?, scan::text(row, 1)?)))
            .transpose()
    };
    let declared = declared().context(|| format!("store: reading {namespace}/{collection}"))?;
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

fn decode_fields(json: &[u8]) -> Result<Vec<FieldSpec>> {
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
                spec.kind = read;
            }
        }
        Ok(spec)
    });
    specs.collect()
}
