//! The migration of Go's internal/store/garden_profiles.go.

use attn_garden::garden;
use attn_rt::golang;
use rusqlite::Connection;

use super::documents::{FieldSpec, alter_collection_table, read_collection};
use super::profile_migration::load_profile_migration;
use crate::error::{Error, Result};

pub fn migrate_garden_profiles(conn: &Connection) -> Result<()> {
    let manifest = load_profile_migration(conn)?;
    for collection in [garden::COLLECTION_SEEDS, garden::COLLECTION_REVIEW_RUNS] {
        let Some(found) = read_collection(conn, garden::NAMESPACE, collection)? else {
            continue;
        };
        let mut fields = found.fields.clone();
        if !fields.iter().any(|field| field.name == "profile_id") {
            fields.push(FieldSpec {
                name: "profile_id".to_string(),
                r#type: "string".to_string(),
            });
        }
        alter_collection_table(conn, &found.table, &found.fields, &fields)?;
        let encoded = golang::json(&fields).map_err(|err| Error::new(err.to_string()))?;
        conn.execute(
            "UPDATE document_collections SET fields_json = ? WHERE namespace = ? AND collection = ?",
            [encoded.as_str(), garden::NAMESPACE, collection],
        )?;
        conn.execute(
            &format!(
                "UPDATE {} SET body = json_set(body, '$.profile_id', ?), rev = rev + 1",
                found.table
            ),
            [&manifest.profile_id],
        )?;
    }
    conn.execute(
        "UPDATE delegation_operations SET request_json = json_set(request_json, '$.profile_id', coalesce(nullif(profile_id, ''), ?))
		WHERE coalesce(json_extract(request_json, '$.profile_id'), '') = ''",
        [&manifest.profile_id],
    )?;
    Ok(())
}
