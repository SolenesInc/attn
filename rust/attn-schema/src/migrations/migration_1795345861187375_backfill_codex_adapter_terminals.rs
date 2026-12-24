//! Go's internal/store/migration_1795345861187375_backfill_codex_adapter_terminals.go.

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::scan;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let mut profiles = Vec::new();
    {
        let mut statement =
            tx.prepare(r"SELECT DISTINCT profile_id FROM sessions WHERE profile_id != ''")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            profiles.push(scan::text(row, 0)?);
        }
    }
    for profile in profiles {
        let sum = Sha256::digest(&profile.0);
        let digits: String = sum[..4].iter().map(|byte| format!("{byte:02x}")).collect();
        tx.execute(
            r"INSERT OR IGNORE INTO adapter_terminals (terminal_id, owner) VALUES (?, 'codex-shared')",
            [format!("codex-server-{digits}")],
        )?;
    }
    Ok(())
}
