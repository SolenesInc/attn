//! Go's internal/store/migration_1792096233604386_crew_member_file_names.go.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};

use crate::documents::collection_table;
use crate::error::Result;
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(table) = collection_table(tx, "core/crew", "members")? else {
        return Ok(());
    };
    let mut letters = BTreeMap::new();
    {
        let mut statement = tx.prepare(&format!(
            "SELECT id, json_extract(body, '$.letter_path') FROM {table} WHERE coalesce(json_extract(body, '$.letter_path'), '') != ''"
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let (id, letter_path) = (scan::text(row, 0)?, scan::text(row, 1)?);
            letters.insert(id, Text(base(&letter_path.0).to_vec()));
        }
    }
    for (id, file_name) in letters {
        tx.execute(
            &format!("UPDATE {table} SET body=json_set(body, '$.letter_file', ?) WHERE id=?"),
            params![file_name, id],
        )?;
    }
    tx.execute_batch(&format!(
        "UPDATE {table} SET body=json_remove(body, '$.home_dir', '$.charter_path', '$.letter_path')"
    ))?;
    Ok(())
}

/// Go's path.Base.
pub(super) fn base(path: &[u8]) -> &[u8] {
    if path.is_empty() {
        return b".";
    }
    let end = path
        .iter()
        .rposition(|&byte| byte != b'/')
        .map_or(0, |last| last + 1);
    let path = &path[..end];
    let name = path.rsplit(|&byte| byte == b'/').next().unwrap_or_default();
    if name.is_empty() { b"/" } else { name }
}
