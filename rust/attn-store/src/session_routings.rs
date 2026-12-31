use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::machinename::{self, NameError, reserved_routing_name};
use attn_foundation::setting::DELEGATION_ROUTING;
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::golang::text::equal_fold;
use rusqlite::{Connection, OptionalExtension};

use crate::bus::append_facts_for_ids;
use crate::error::Result;
use crate::files::Files;
use crate::machines::read_groups;
use crate::sql::Sql;
use crate::store::Store;

/// The names of the facts that a routing which is forgotten with its machine or group writes.
#[derive(Clone, Copy, Default)]
pub struct RoutingFacts {
    pub session_routing_changed: &'static str,
    pub setting_changed: &'static str,
}

/// Forgets each routing that names no machine and no group, so that a saved one always names something. Answers whether
/// the home's own went.
pub(crate) fn forget_lost_routings(
    tx: &Connection,
    facts: RoutingFacts,
    now: SystemTime,
) -> Result<bool> {
    let query = "SELECT id, name, transport = 'self', groups FROM machines";
    let rows = tx.all(query, [], |row| {
        let machine = machinename::Machine {
            id: row.get(0)?,
            name: row.get(1)?,
            home: row.get(2)?,
        };
        Ok((machine, row.get::<String>(3)?))
    })?;
    let (mut machines, mut groups) = (Vec::new(), Vec::new());
    for (machine, of) in rows {
        machines.push(machine);
        groups.extend(read_groups(&of)?);
    }
    let lost = |routing: &str| {
        let routing = routing.trim();
        !routing.is_empty()
            && !reserved_routing_name(routing)
            && !groups.iter().any(|group| equal_fold(group, routing))
            && matches!(
                machinename::read(routing, &machines),
                Err(NameError::Unknown { .. })
            )
    };
    let query = "SELECT session_id, routing FROM session_routings";
    let set: Vec<(String, String)> = tx.all(query, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let forgotten = set.into_iter().filter(|(_, routing)| lost(routing));
    let forgotten: Vec<String> = forgotten.map(|(session, _)| session).collect();
    for session in &forgotten {
        tx.exec("DELETE FROM session_routings WHERE session_id=?", [session])?;
    }
    append_facts_for_ids(tx, facts.session_routing_changed, &forgotten, now)?;
    let key = &*DELEGATION_ROUTING.key;
    let query = "SELECT COALESCE(value,'') FROM settings WHERE key=?";
    let homes: Option<String> = tx.value(query, [key]).optional()?;
    if !homes.is_some_and(|routing| lost(&routing)) {
        return Ok(false);
    }
    tx.exec("DELETE FROM settings WHERE key=?", [key])?;
    append_facts_for_ids(tx, facts.setting_changed, &[key.into()], now)?;
    Ok(true)
}

/// How each session delegates, where that is not the default. No method here takes the store's lock.
impl Store {
    /// "" goes back to the default.
    pub(crate) async fn set_session_routing(
        &self,
        session: &str,
        routing: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (session, routing) = (session.to_string(), routing.to_string());
        let set = move |files: &Files| {
            if routing.is_empty() {
                let query = "DELETE FROM session_routings WHERE session_id=?";
                return files.exec_with_facts(query, [&session], &facts).map(drop);
            }
            files.exec_with_facts(
                "INSERT INTO session_routings (session_id, routing) VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET routing = excluded.routing",
                [&session, &routing],
                &facts,
            )?;
            Ok(())
        };
        self.0.unlocked_write(set).await
    }

    pub async fn session_routings(&self) -> Result<HashMap<SessionID, String>> {
        let query = "SELECT session_id, routing FROM session_routings";
        let read = move |home: &rusqlite::Connection| {
            let rows = home.all(query, [], |row| Ok((row.scalar(0)?, row.get(1)?)));
            Ok(rows?.into_iter().collect())
        };
        self.0.unlocked_read(read).await
    }
}
