use std::collections::{BTreeMap, HashSet};

use attn_protocol::{CopyRow, SessionID};
use attn_rt::golang;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, Params, params_from_iter};

use crate::error::{Doing, Result, StoreError};
use crate::mirror_db::MirrorTable;
use crate::sql::Sql;
use crate::store::Store;

pub(crate) const SESSIONS: &str = "sessions";
pub(crate) const SETTINGS: &str = "settings";
pub(crate) const TERMINAL_BINDINGS: &str = "terminal_bindings";
pub(crate) const APPROVAL_RULES: &str = "approval_rules";

/// Copies for an outpost, and the entries to acknowledge once it has them.
#[derive(Debug, Clone, Default)]
pub struct OutboxBatch {
    pub ids: Vec<i64>,
    pub rows: Vec<CopyRow>,
}

pub(crate) struct OutboxEntry {
    pub id: i64,
    pub table: String,
    pub key: String,
}

pub(crate) fn copy_seq(home: &Connection) -> rusqlite::Result<i64> {
    home.value(
        "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'outpost_outbox'), 0)",
        [],
    )
}

pub(crate) fn query_outbox(home: &Connection, host: &str) -> rusqlite::Result<Vec<OutboxEntry>> {
    home.all(
        "SELECT id, tbl, key FROM outpost_outbox WHERE host = ? ORDER BY id",
        [host],
        |row| {
            Ok(OutboxEntry {
                id: row.get(0)?,
                table: row.get(1)?,
                key: row.get(2)?,
            })
        },
    )
}

/// The rows that the entry stands for, as they are now. A row that is gone has no columns, and a terminal's place brings
/// its session along when the batch does not carry it yet.
pub(crate) fn current_copy_rows(
    home: &Connection,
    host: &str,
    entry: &OutboxEntry,
    carried: &HashSet<SessionID>,
) -> Result<Vec<CopyRow>> {
    let (table, key) = (entry.table.as_str(), entry.key.as_str());
    let row = match table {
        SETTINGS => copy_row(
            home,
            table,
            key,
            "SELECT * FROM settings WHERE key = ?",
            [key],
        )?,
        SESSIONS => copy_row(
            home,
            table,
            key,
            "SELECT * FROM sessions WHERE id = ? AND host = ? AND closed_at = ''",
            [key, host],
        )?,
        APPROVAL_RULES => copy_row(
            home,
            table,
            key,
            "SELECT * FROM approval_rules WHERE id = ?",
            [key],
        )?,
        TERMINAL_BINDINGS => {
            let row = copy_row(
                home,
                table,
                key,
                "SELECT b.* FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id WHERE b.terminal_id = ? AND s.host = ? AND s.closed_at = ''",
                [key, host],
            )?;
            let Some(columns) = &row.columns else {
                return Ok(vec![row]);
            };
            let session = columns.get("session_id").and_then(|id| id.as_str());
            let session = session.unwrap_or_default().to_string();
            if carried.contains(&session) {
                return Ok(vec![row]);
            }
            let owner = copy_row(
                home,
                SESSIONS,
                &session,
                "SELECT * FROM sessions WHERE id = ? AND closed_at = ''",
                [&session],
            )?;
            return Ok(vec![owner, row]);
        }
        unknown => {
            return Err(StoreError::new(format!(
                "outpost outbox entry {} names unknown table {}",
                entry.id,
                golang::quote(unknown)
            )));
        }
    };
    Ok(vec![row])
}

pub(crate) fn copy_row(
    home: &Connection,
    table: &str,
    key: &str,
    query: &str,
    params: impl Params,
) -> Result<CopyRow> {
    let columns = home
        .one(query, params, |row| {
            let names = row.as_ref().column_names();
            let values = names.enumerate();
            values
                .map(|(at, name)| Ok((name.to_string(), wire_value(row.get_ref(at)?))))
                .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        })
        .optional()?;
    Ok(CopyRow {
        table: table.into(),
        key: key.into(),
        columns,
        seq: 0,
    })
}

/// A stored value as Go's encoding/json writes it.
fn wire_value(value: ValueRef) -> serde_json::Value {
    use base64::Engine;
    match value {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(number) => number.into(),
        ValueRef::Real(number) => number.into(),
        ValueRef::Text(text) => String::from_utf8_lossy(text).into(),
        ValueRef::Blob(bytes) => base64::prelude::BASE64_STANDARD.encode(bytes).into(),
    }
}

/// A value off the wire. Go reads every number there as a float, which a column of whole numbers stores as a whole one.
fn stored_value(value: &serde_json::Value) -> Result<Value> {
    Ok(match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(yes) => Value::Integer(i64::from(*yes)),
        serde_json::Value::Number(number) => Value::Real(number.as_f64().unwrap_or_default()),
        serde_json::Value::String(text) => Value::Text(text.clone()),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            return Err(StoreError::new(format!(
                "unsupported type {}",
                golang::type_name(value)
            )));
        }
    })
}

/// Ends what the sessions owe and drops them with their terminals. `which` is a condition on the sessions table.
pub(crate) fn delete_mirrored_sessions(
    tx: &Connection,
    now: &str,
    which: &str,
    params: &[&dyn rusqlite::ToSql],
) -> Result<()> {
    let selected = format!("SELECT id FROM sessions WHERE {which}");
    crate::turn::settle_owed_turns(tx, now, &selected, params).doing(|| "settle copied turns")?;
    tx.exec(
        &format!("DELETE FROM terminal_bindings WHERE session_id IN ({selected})"),
        params,
    )
    .doing(|| "drop copied terminal_bindings")?;
    tx.exec(&format!("DELETE FROM sessions WHERE {which}"), params)
        .doing(|| "drop copied sessions")?;
    Ok(())
}

/// Writes a copied row over the one that is there. A column that this build does not know is left out.
pub(crate) fn upsert_copy_row(
    tx: &Connection,
    table: &MirrorTable,
    row: &CopyRow,
    known: &HashSet<String>,
) -> Result<()> {
    let columns = row.columns.iter().flatten();
    let key_column = table.primary_key;
    let key = row
        .columns
        .as_ref()
        .and_then(|columns| columns.get(key_column));
    if key.and_then(|key| key.as_str()) != Some(&row.key) {
        let shown = match key {
            None | Some(serde_json::Value::Null) => "<nil>".to_string(),
            Some(serde_json::Value::String(text)) => text.clone(),
            Some(other) => golang::json(other)?,
        };
        return Err(StoreError::new(format!(
            "column {key_column} is {shown}, not the row key"
        )));
    }
    let (mut names, mut updates, mut values) = (Vec::new(), Vec::new(), Vec::new());
    for (name, value) in columns.filter(|(name, _)| known.contains(*name)) {
        names.push(name.as_str());
        values.push(stored_value(value)?);
        if name != key_column {
            updates.push(format!("{name} = excluded.{name}"));
        }
    }
    let on_conflict = match updates.is_empty() {
        true => "NOTHING".to_string(),
        false => format!("UPDATE SET {}", updates.join(", ")),
    };
    tx.exec(
        &format!(
            "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT({key_column}) DO {on_conflict}",
            table.name,
            names.join(", "),
            vec!["?"; names.len()].join(", "),
        ),
        params_from_iter(values),
    )?;
    Ok(())
}

pub(crate) fn table_columns(tx: &Connection, table: &str) -> Result<HashSet<String>> {
    let names: Vec<String> = tx.column("SELECT name FROM pragma_table_info(?)", [table])?;
    if names.is_empty() {
        return Err(StoreError::new(format!("no columns for {table}")));
    }
    Ok(names.into_iter().collect())
}

impl Store {
    /// Where the session runs, whether that is a copy, or None for a session that nobody knows.
    pub async fn session_host(&self, id: &str) -> Option<(String, bool)> {
        let id = id.to_string();
        let find = move |files: &crate::Files| {
            let host = "SELECT host FROM sessions WHERE id = ?";
            let (first, copied) = files.of_session(&id);
            if let Ok(host) = first.value(&format!("{host} AND closed_at = ''"), [&id]) {
                return Ok(Some((files.wire_host(host), copied)));
            }
            if let Some(Ok(host)) = files.mirror().map(|mirror| mirror.value(host, [&id])) {
                return Ok(Some((host, true)));
            }
            let stored = files.home().value(host, [&id]).ok();
            Ok(stored.map(|host| (host, false)))
        };
        self.0.or_log("SessionHost", self.0.read(find).await)
    }
}
