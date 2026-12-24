//! Go's internal/store/garden_watch_migration.go.

use attn_garden::garden;
use attn_rt::golang;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, params};

use super::sqlite::now;
use crate::documents::read_collection;
use crate::error::{Context, Error, Result};
use crate::go_json;
use crate::scan;

pub fn migrate_garden_dispatch_watches(conn: &Connection) -> Result<()> {
    let Some(dispatches) = read_collection(conn, garden::NAMESPACE, garden::COLLECTION_DISPATCHES)?
    else {
        return Ok(());
    };
    let Some(seeds) = read_collection(conn, garden::NAMESPACE, garden::COLLECTION_SEEDS)? else {
        return Ok(());
    };
    let mut statement = conn.prepare(&format!("SELECT body FROM {}", dispatches.table))?;
    let mut rows = statement.query([])?;
    let mut watches = Vec::new();
    while let Some(row) = rows.next()? {
        let body = match row.get_ref(0)? {
            ValueRef::Null => Vec::new(),
            _ => scan::text(row, 0)?.0,
        };
        let dispatch = go_json::valid(&body)
            .map_err(|err| format!("this dispatch's stored body is not readable: {err}"))
            .and_then(|_| garden::decode_dispatch(&body))
            .map_err(|err| Error::new(format!("decode dispatch subscription: {err}")))?;
        if !dispatch.dispatcher_session.is_empty() && !dispatch.crown.is_empty() {
            watches.push((dispatch.dispatcher_session, dispatch.crown));
        }
    }
    for (watcher_session_id, seed_id) in watches {
        conn.execute(
            &format!(
                "INSERT OR IGNORE INTO garden_seed_watches(watcher_session_id, seed_id, created_at)
   SELECT ?, id, ? FROM {} WHERE id = ?",
                seeds.table
            ),
            params![watcher_session_id, golang::sortable(now()), seed_id],
        )
        .context(|| "convert dispatch subscription".to_string())?;
    }
    Ok(())
}
