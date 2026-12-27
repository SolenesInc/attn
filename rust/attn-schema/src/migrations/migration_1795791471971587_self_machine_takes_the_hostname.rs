//! Go's internal/store/migration_1795791471971587_self_machine_takes_the_hostname.go.

use attn_rt::golang;
use attn_rt::golang::text::equal_fold;
use rusqlite::Connection;

use crate::Log;
use crate::error::Result;
use crate::sqlite::short_hostname;

pub(super) fn apply(tx: &Connection, log: Log<'_>) -> Result<()> {
    let name = short_hostname();
    let holders: i64 = tx.query_row(
        r#"SELECT count(*) FROM machines WHERE transport != 'self' AND lower(name) = lower(?)"#,
        [&name],
        |row| row.get(0),
    )?;
    if holders > 0 || equal_fold(&name, "home") {
        log(format!(
            "[store] this machine's own row stays nameless: another machine is named {}; home and its id still name it",
            golang::quote(&name)
        ));
        return Ok(());
    }
    tx.execute(
        r#"UPDATE machines SET name = ? WHERE transport = 'self' AND name = ''"#,
        [&name],
    )?;
    Ok(())
}
