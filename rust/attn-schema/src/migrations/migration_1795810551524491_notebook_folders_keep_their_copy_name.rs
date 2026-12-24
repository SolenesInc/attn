//! Go's internal/store/migration_1795810551524491_notebook_folders_keep_their_copy_name.go.

use std::collections::BTreeMap;

use attn_documents::notebook::copy_name;
use attn_rt::golang::tolerant_text;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    tx.execute_batch(
        r#"ALTER TABLE notebook_folders ADD COLUMN copy_name TEXT NOT NULL DEFAULT ''"#,
    )?;
    let rows =
        scan::rows_before_an_error(tx, r#"SELECT id, root_path FROM notebook_folders"#, |row| {
            Ok((scan::text(row, 0)?, scan::text(row, 1)?))
        })?;
    let roots: BTreeMap<Text, Text> = rows.into_iter().collect();
    for (id, root) in roots {
        tx.execute(
            r#"UPDATE notebook_folders SET copy_name = ? WHERE id = ?"#,
            params![copy_name(&tolerant_text(&root.0)), id],
        )?;
    }
    Ok(())
}
