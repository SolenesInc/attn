use std::time::SystemTime;

use attn_foundation::who::Party;
use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::error::{Doing, Result};
use crate::sql::Sql;

/// Who hears of what happens to a seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedWatch {
    pub watcher: Party,
    pub seed_id: String,
}

/// True when there was a watch to write, also one that was there already.
pub(crate) fn subscribe(tx: &Connection, watches: &[SeedWatch], now: SystemTime) -> Result<bool> {
    let mut subscribed = false;
    for SeedWatch { watcher, seed_id } in watches {
        if seed_id.is_empty() {
            continue;
        }
        tx.exec(
            "INSERT OR IGNORE INTO garden_seed_watches(watcher, seed_id, created_at) VALUES (?, ?, ?)",
            params![watcher, seed_id, golang::sortable(now)],
        )
        .doing(|| format!("subscribe {watcher} to {seed_id}"))?;
        subscribed = true;
    }
    Ok(subscribed)
}
