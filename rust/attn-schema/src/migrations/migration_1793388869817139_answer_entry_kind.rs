//! Go's internal/store/migration_1793388869817139_answer_entry_kind.go.

use attn_rt::{clock, golang};
use rusqlite::Connection;

use crate::documents::collection_table;
use crate::error::Result;
use crate::sqlite::object_exists;

const ANSWERS: &str = r"json_extract(body, '$.kind') = 'note'
		AND COALESCE(json_extract(body, '$.author_session'), '') = ''
		AND COALESCE(json_extract(body, '$.author_member'), '') = ''
		AND json_extract(body, '$.body') GLOB '🙋 The user answered*'";

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let Some(table) = collection_table(tx, "core/garden", "notes")? else {
        return Ok(());
    };
    if object_exists(tx, &format!("{table}_text"))? {
        tx.execute_batch(&format!(
            "UPDATE {table}_text SET fields_json = json_set(fields_json, '$.kind', 'answer')
			WHERE id IN (SELECT id FROM {table} WHERE {ANSWERS})"
        ))?;
    }
    let stamp = golang::sortable(clock::process().wall());
    tx.execute(
        &format!(
            "UPDATE {table} SET body = json_set(body, '$.kind', 'answer'), rev = rev + 1, updated_at = ?
		WHERE {ANSWERS}"
        ),
        [stamp],
    )?;
    Ok(())
}
