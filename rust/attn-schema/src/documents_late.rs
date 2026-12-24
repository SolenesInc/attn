//! What migrations need of Go's internal/store/documents.go.

use rusqlite::Connection;

use crate::error::{Context, Error, Result};
use crate::go_json_late::{self as go_json, Value};
use crate::scan;

/// Go's readCollection: the table of a collection that is declared.
pub(crate) fn read_collection(
    conn: &Connection,
    namespace: &str,
    collection: &str,
) -> Result<Option<String>> {
    let reading = || format!("store: reading {namespace}/{collection}");
    let found = scan::first_row(
        conn,
        "SELECT id, fields_json FROM document_collections WHERE namespace = ? AND collection = ?",
        [namespace, collection],
        |row| Ok((scan::int64(row, 0)?, scan::text(row, 1)?)),
    )
    .context(reading)?;
    let Some((id, fields)) = found else {
        return Ok(None);
    };
    check_fields(&fields.0).map_err(|err| {
        Error::new(format!(
            "store: decoding fields for {namespace}/{collection}: {err}"
        ))
    })?;
    Ok(Some(format!("doc_{id}")))
}

fn check_fields(fields: &[u8]) -> std::result::Result<(), String> {
    let json = go_json::unmarshal(fields)?;
    let root = json.root();
    match json.value(root) {
        Value::Null => return Ok(()),
        Value::Array(_) => {}
        _ => {
            let found = json.kind(root);
            return Err(go_json::type_error(found, "", &[], "[]docstore.FieldSpec"));
        }
    }
    for (at, &item) in json.items(root).iter().enumerate() {
        let mut path = vec![at.to_string()];
        match json.value(item) {
            Value::Null => continue,
            Value::Object(_) => {}
            _ => {
                let found = json.kind(item);
                return Err(go_json::type_error(found, "", &path, "docstore.FieldSpec"));
            }
        }
        for (name, member) in json.members(item) {
            let go_type = match go_json::field(name, &["name", "type"]) {
                Some("name") => "string",
                Some(_) => "docstore.FieldType",
                None => continue,
            };
            if !matches!(json.value(*member), Value::Null | Value::String(_)) {
                path.push(name.clone());
                return Err(go_json::type_error(json.kind(*member), "", &path, go_type));
            }
        }
    }
    Ok(())
}
