//! What must follow a change in machine.db: the facts about it, and jobs. They are saved with it, and wait there until they
//! are in home.db, which has the log and the queue.

use std::time::SystemTime;

use attn_foundation::crashpoint;
use attn_machine::jobs::{EnqueueOptions, NewJob, Which};
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::files::{Files, begin};
use crate::job_store::enqueue_in;
use crate::jobs::find_job;
use crate::sql::{Row, Sql};
use crate::store::Store;

const FACTS_WAITING: &str = "facts-waiting";
const FACTS_CARRIED: &str = "facts-carried";
const JOBS_WAITING: &str = "jobs-waiting";
const JOBS_CARRIED: &str = "jobs-carried";

/// A job that is saved with a change of machine.db. It has no key, so carrying it twice is the same as carrying it once.
#[derive(Clone, Debug)]
pub struct WaitingJob {
    pub id: String,
    pub kind: String,
    /// JSON.
    pub payload: String,
}

impl WaitingJob {
    pub fn new(kind: &str, payload: String) -> WaitingJob {
        WaitingJob {
            id: uuid::Uuid::new_v4().to_string(),
            kind: kind.into(),
            payload,
        }
    }
}

/// What must follow a change.
#[derive(Default)]
pub(crate) struct Following {
    pub facts: Vec<Event>,
    pub jobs: Vec<WaitingJob>,
}

impl From<Vec<Event>> for Following {
    fn from(facts: Vec<Event>) -> Following {
        Following {
            facts,
            jobs: Vec::new(),
        }
    }
}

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
fn carry_waiting_facts(home: &Connection, machine: &Connection) -> Result<()> {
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

/// Brings the jobs that wait in machine.db to the queue. One that the queue has already is only removed here.
fn carry_waiting_jobs(home: &Connection, machine: &Connection, now: SystemTime) -> Result<()> {
    let query = "SELECT seq, id, kind, payload FROM waiting_jobs ORDER BY seq";
    let waiting = machine.all(query, [], |row| {
        let job = WaitingJob {
            id: row.get(1)?,
            kind: row.get(2)?,
            payload: row.get(3)?,
        };
        Ok((row.get::<i64>(0)?, job))
    })?;
    let Some(last) = waiting.last().map(|(seq, _)| *seq) else {
        return Ok(());
    };
    crashpoint::at_blocking(JOBS_WAITING);
    let tx = begin(home)?;
    for (_, WaitingJob { id, kind, payload }) in waiting {
        if find_job(&tx, &Which::id(&id))?.is_some() {
            continue;
        }
        let options = EnqueueOptions {
            payload,
            ..EnqueueOptions::default()
        };
        enqueue_in(&tx, NewJob { id, kind, options }, now)?;
    }
    tx.commit()?;
    crashpoint::at_blocking(JOBS_CARRIED);
    machine.exec("DELETE FROM waiting_jobs WHERE seq <= ?", [last])?;
    Ok(())
}

/// Brings to home.db what waits in machine.db. The jobs come after the facts and by themselves, because a home that is
/// moving takes facts and refuses jobs. What cannot be carried now waits for the next carry. True when nothing waits.
pub(crate) fn carry_waiting(
    home: &Connection,
    machine: &Connection,
    now: SystemTime,
    log: impl Fn(String),
) -> bool {
    let facts = carry_waiting_facts(home, machine)
        .inspect_err(|err| log(format!("carry waiting facts: {err}")));
    let jobs = carry_waiting_jobs(home, machine, now)
        .inspect_err(|err| log(format!("carry waiting jobs: {err}")));
    facts.is_ok() && jobs.is_ok()
}

impl Files<'_> {
    /// Saves a change of machine.db, and what the change says must follow it, in one transaction. The caller holds the
    /// machine store's lock.
    pub(crate) fn save_with_following<T, F: Into<Following>>(
        &self,
        change: impl FnOnce(&Connection) -> Result<(T, F)>,
    ) -> Result<T> {
        let tx = begin(self.machine())?;
        let (changed, following) = change(&tx)?;
        let Following { facts, jobs } = following.into();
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
        for job in jobs {
            let query = "INSERT INTO waiting_jobs (id, kind, payload) VALUES (?, ?, ?)";
            tx.exec(query, [job.id, job.kind, job.payload])?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// For after `save_with_following`, under the store's lock. True when nothing waits any longer.
    pub(crate) fn carry_following(&self) -> bool {
        let now = self.store.clock.now();
        carry_waiting(self.home(), self.machine(), now, |line| {
            self.store.log(line)
        })
    }
}

impl Store {
    /// Carries what waited while the home was moving.
    pub async fn carry_following(&self) -> Result<bool> {
        self.0.locked(|files| Ok(files.carry_following())).await
    }
}
