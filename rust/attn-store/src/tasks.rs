use std::time::SystemTime;

use crate::error::{Doing, Result};
use crate::jobs::{JobRecord, upsert_job};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

/// A record of the retired task runner.
#[derive(Clone, Debug)]
pub struct LegacyTaskRecord {
    pub id: String,
    pub kind: String,
    pub subject: String,
    pub state: String,
    pub attempts: i64,
    pub next_attempt_at: Option<SystemTime>,
    pub last_error: String,
    pub meta_json: String,
    pub requeued: bool,
    pub created_at: Option<SystemTime>,
    pub updated_at: Option<SystemTime>,
}

fn legacy_task(row: &Row) -> rusqlite::Result<LegacyTaskRecord> {
    let time = |column| Ok::<_, rusqlite::Error>(parse_store_time(&row.get::<String>(column)?));
    Ok(LegacyTaskRecord {
        id: row.get(0)?,
        kind: row.get(1)?,
        subject: row.get(2)?,
        state: row.get(3)?,
        attempts: row.get(4)?,
        next_attempt_at: time(5)?,
        last_error: row.get(6)?,
        meta_json: row.get(7)?,
        requeued: row.get::<i64>(8)? != 0,
        created_at: time(9)?,
        updated_at: time(10)?,
    })
}

impl Store {
    /// Writes the job that `adopt` makes of each record that is not done, and then empties the table. All or nothing. It
    /// answers how many records there were.
    pub async fn migrate_legacy_tasks(
        &self,
        mut adopt: impl FnMut(LegacyTaskRecord) -> JobRecord + Send + 'static,
    ) -> Result<usize> {
        self.0
            .unlocked_write(move |files| {
                let migrating = || "store: migrate legacy tasks";
                let tx = files.begin().doing(migrating)?;
                let query = "SELECT id, kind, subject, state, attempts, next_attempt_at, last_error, meta_json, requeued, created_at, updated_at
		 FROM tasks WHERE state <> 'done'";
                let mut listed = tx.prepare_cached(query).doing(migrating)?;
                let owed: Vec<LegacyTaskRecord> = listed
                    .query_map([], |row| legacy_task(&Row::of(row)))
                    .doing(migrating)?
                    .collect::<rusqlite::Result<_>>()
                    .doing(|| "store: scan legacy task")?;
                drop(listed);
                let count = owed.len();
                for record in owed {
                    let id = record.id.clone();
                    upsert_job(&tx, &adopt(record))
                        .doing(|| format!("store: migrate legacy task {id}"))?;
                }
                tx.exec("DELETE FROM tasks", [])
                    .doing(|| "store: clear legacy tasks")?;
                tx.commit().doing(|| "store: commit legacy task handover")?;
                Ok(count)
            })
            .await
    }
}
