//! Go's internal/store/automation_ids_migration.go.

use rusqlite::Connection;

use crate::error::Result;
use crate::scan;
use crate::sqlite::table_columns;

pub fn migrate_automation_ids(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TEMP TABLE automation_id_map (old_id TEXT PRIMARY KEY, new_id INTEGER UNIQUE);
 INSERT INTO automation_id_map SELECT id, row_number() OVER (ORDER BY created_at, id) FROM automation_definitions;",
    )?;
    let tables = [
        "automation_definitions",
        "automation_occurrences",
        "automation_runs",
        "automation_provider_cursors",
        "automation_review_request_edges",
        "automation_continuity_bindings",
    ];
    for table in tables {
        let schema = scan::one_row(
            conn,
            "SELECT sql FROM sqlite_master WHERE type='table' AND name=?",
            [table],
            |row| scan::text(row, 0),
        )?;
        let mut schema = schema.into_string();
        let indexes = scan::all_rows(
            conn,
            "SELECT sql FROM sqlite_master WHERE type='index' AND tbl_name=? AND sql IS NOT NULL ORDER BY name",
            [table],
            |row| scan::text(row, 0),
        )?;
        let columns = table_columns(conn, table)?;
        let temporary = format!("{table}_numeric");
        schema = schema.replacen(table, &temporary, 1);
        let definitions = table == "automation_definitions";
        schema = match definitions {
            true => schema.replacen(
                "id TEXT PRIMARY KEY",
                "id INTEGER PRIMARY KEY AUTOINCREMENT",
                1,
            ),
            false => schema.replacen(
                "definition_id TEXT NOT NULL",
                "definition_id INTEGER NOT NULL",
                1,
            ),
        };
        conn.execute_batch(&schema)?;
        let select_columns: Vec<String> = columns
            .iter()
            .map(|column| match column.as_str() {
                "id" if definitions => "mapping.new_id".to_string(),
                "definition_id" if !definitions => "mapping.new_id".to_string(),
                "spec_json" if definitions => {
                    "json_set(source.spec_json, '$.id', mapping.new_id)".to_string()
                }
                column => format!("source.{column}"),
            })
            .collect();
        let identity = if definitions { "id" } else { "definition_id" };
        conn.execute_batch(&format!(
            "INSERT INTO {temporary} ({}) SELECT {} FROM {table} AS source JOIN automation_id_map AS mapping ON mapping.old_id=source.{identity}",
            columns.join(","),
            select_columns.join(",")
        ))?;
        conn.execute_batch(&format!("DROP TABLE {table}"))?;
        conn.execute_batch(&format!("ALTER TABLE {temporary} RENAME TO {table}"))?;
        for index in indexes {
            conn.execute_batch(&index.into_string())?;
        }
    }
    conn.execute_batch("DROP TABLE automation_id_map")?;
    Ok(())
}
