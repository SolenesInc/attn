use rusqlite::Connection;

use crate::error::Result;
use crate::sql::Sql;

pub(crate) fn delete_bot_versions(tx: &Connection, bot_column: &str, value: &str) -> Result<()> {
    let query = format!(
        "DELETE FROM bot_versions WHERE bot_id IN (SELECT id FROM bots WHERE {bot_column} = ?)"
    );
    tx.exec(&query, [value])?;
    Ok(())
}
