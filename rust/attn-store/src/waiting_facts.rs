//! Facts about a change in machine.db. They are saved with it, and wait there until they are in the log in home.db.

use attn_foundation::crashpoint;
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::files::{Files, begin};
use crate::sql::{Row, Sql};

const FACTS_WAITING: &str = "facts-waiting";
const FACTS_CARRIED: &str = "facts-carried";

struct WaitingFact {
    seq: i64,
    id: String,
    name: String,
    subject: String,
    payload: String,
    source: String,
    created_at: String,
}

fn waiting_fact(row: &Row) -> rusqlite::Result<WaitingFact> {
    Ok(WaitingFact {
        seq: row.get(0)?,
        id: row.get(1)?,
        name: row.get(2)?,
        subject: row.get(3)?,
        payload: row.get(4)?,
        source: row.get(5)?,
        created_at: row.get(6)?,
    })
}

/// Brings the facts that wait in machine.db to the log, in the order they were saved. One that the log has already, from a
/// carry that was cut off, is only removed here.
pub(crate) fn carry_waiting_facts(home: &Connection, machine: &Connection) -> Result<()> {
    let query = "SELECT seq, id, name, subject, payload, source, created_at FROM waiting_facts ORDER BY seq";
    let waiting = machine.all(query, [], waiting_fact)?;
    let Some(last) = waiting.last().map(|fact| fact.seq) else {
        return Ok(());
    };
    crashpoint::at_blocking(FACTS_WAITING);
    let tx = begin(home)?;
    for fact in waiting {
        tx.exec(
            "INSERT INTO bus_events (name, subject, payload, source, created_at, carried_id)
		SELECT ?1, ?2, ?3, ?4, ?5, ?6
		WHERE NOT EXISTS (SELECT 1 FROM bus_events WHERE carried_id = ?6)",
            params![
                fact.name,
                fact.subject,
                fact.payload,
                fact.source,
                fact.created_at,
                fact.id
            ],
        )?;
    }
    tx.commit()?;
    crashpoint::at_blocking(FACTS_CARRIED);
    machine.exec("DELETE FROM waiting_facts WHERE seq <= ?", [last])?;
    Ok(())
}

impl Files<'_> {
    /// Saves a change of machine.db, and the facts that the change answers with, in one transaction. The caller holds the
    /// machine store's lock.
    pub(crate) fn save_with_facts<T>(
        &self,
        change: impl FnOnce(&Connection) -> Result<(T, Vec<Event>)>,
    ) -> Result<T> {
        let tx = begin(self.machine())?;
        let (changed, facts) = change(&tx)?;
        for fact in facts {
            let saved_at = || self.store.clock.wall();
            tx.exec(
                "INSERT INTO waiting_facts (id, name, subject, payload, source, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                [
                    uuid::Uuid::new_v4().to_string(),
                    fact.name,
                    fact.subject,
                    fact.payload,
                    fact.source,
                    golang::rfc3339(fact.created_at.unwrap_or_else(saved_at)),
                ],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// For after `save_with_facts`, under the store's lock. Facts that cannot be carried now wait for the next carry.
    pub(crate) fn carry_facts(&self) {
        if let Err(err) = carry_waiting_facts(self.home(), self.machine()) {
            self.store.log(format!("carry waiting facts: {err}"));
        }
    }
}
