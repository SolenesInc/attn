//! Go's internal/store/garden_watch_migration.go.

use attn_garden::garden;
use attn_rt::golang;
use attn_rt::golang::text::equal_fold;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, params};

use super::sqlite::now;
use crate::documents::read_collection;
use crate::error::{Context, Error, Result};
use crate::go_json::{self, Target};
use crate::scan;

/// What Go's Unmarshal into a garden.Dispatch reads of who watches which seed.
fn watch_of(body: &[u8]) -> Result<(String, String)> {
    let mut dispatcher_session = String::new();
    let mut crown = String::new();
    let members = Target::of("").object(go_json::valid(body)?, "garden.Dispatch")?;
    for (name, value) in members.unwrap_or_default() {
        let at = Target::of("Dispatch").at(&name);
        let is = |known: &str| equal_fold(&name, known);
        if is("session_id") || is("superseded_by") {
            at.named_string(value, "protocol.SessionID")?;
        } else if is("dispatcher_session") {
            if let Some(read) = at.named_string(value, "protocol.SessionID")? {
                dispatcher_session = read;
            }
        } else if is("crown") {
            if let Some(read) = at.string(value)? {
                crown = read;
            }
        } else if is("from_chief") {
            at.boolean(value)?;
        } else if [
            "dispatcher_member",
            "cwd",
            "agent",
            "repository_root",
            "repository_subdir",
            "branch",
            "captured_at",
            "operation_id",
        ]
        .into_iter()
        .any(is)
        {
            at.string(value)?;
        }
    }
    Ok((dispatcher_session, crown))
}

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
        let (dispatcher_session, crown) = watch_of(&body).map_err(|err| {
            Error::new(format!(
                "decode dispatch subscription: this dispatch's stored body is not readable: {err}"
            ))
        })?;
        if !dispatcher_session.is_empty() && !crown.is_empty() {
            watches.push((dispatcher_session, crown));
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
