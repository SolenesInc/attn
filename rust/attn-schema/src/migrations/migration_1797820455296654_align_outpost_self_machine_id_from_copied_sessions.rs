//! Go's internal/store/migration_1797820455296654_align_outpost_self_machine_id_from_copied_sessions.go.

use rusqlite::{Connection, params};

use crate::error::{Context, Result};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let own = scan::first_row(
        tx,
        r#"SELECT id FROM machines WHERE transport = 'self'"#,
        [],
        |row| scan::text(row, 0),
    )?;
    let own = own.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let outposts: i64 = tx.query_row(
        r#"SELECT COUNT(*) FROM machines WHERE transport != 'self'"#,
        [],
        |row| row.get(0),
    )?;
    if outposts > 0 {
        return Ok(());
    }
    let own_sessions: i64 = tx.query_row(
        r#"SELECT COUNT(*) FROM sessions WHERE copied_from = ''"#,
        [],
        |row| row.get(0),
    )?;
    if own_sessions > 0 {
        return Ok(());
    }
    let hosts = scan::all_rows(
        tx,
        r#"SELECT DISTINCT host FROM sessions WHERE copied_from != '' AND host != ''"#,
        [],
        |row| scan::text(row, 0),
    )?;
    let [target] = hosts.as_slice() else {
        return Ok(());
    };
    if *target == own {
        return Ok(());
    }
    tx.execute(
        r#"UPDATE machines SET id = ? WHERE id = ? AND transport = 'self'"#,
        params![target, own],
    )?;
    for table in [
        "asks",
        "ask_references",
        "recent_locations",
        "file_activity",
        "markdown_annotation_drafts",
        "code_nav_setups",
        "view_drafts",
        "view_sends",
        "repository_choices",
    ] {
        let update = [
            r#"UPDATE OR IGNORE "#,
            table,
            r#" SET host = ? WHERE host = ?"#,
        ]
        .concat();
        move_rows(
            tx,
            table,
            &update,
            &[r#"DELETE FROM "#, table, r#" WHERE host = ?"#].concat(),
            target,
            &own,
        )?;
    }
    for table in ["views", "view_started"] {
        let update = [
            r#"UPDATE OR IGNORE "#,
            table,
            r#" SET machine_id = ? WHERE machine_id = ?"#,
        ]
        .concat();
        move_rows(
            tx,
            table,
            &update,
            &[r#"DELETE FROM "#, table, r#" WHERE machine_id = ?"#].concat(),
            target,
            &own,
        )?;
    }
    Ok(())
}

fn move_rows(
    tx: &Connection,
    table: &str,
    update: &str,
    delete: &str,
    target: &Text,
    own: &Text,
) -> Result<()> {
    tx.execute(update, params![target, own])
        .context(|| table.to_string())?;
    tx.execute(delete, params![own])
        .context(|| table.to_string())?;
    Ok(())
}
