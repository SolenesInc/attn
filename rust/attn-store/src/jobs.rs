use std::time::SystemTime;

use attn_machine::jobs::Which;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, Params, params};

use crate::error::{Doing, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

/// A job's row. A time that is not set, or that does not read, is Go's zero time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    pub id: String,
    pub kind: String,
    pub unique_key: String,
    pub priority: i64,
    pub payload: String,
    pub result: String,
    pub state: String,
    pub attempts: i64,
    pub max_attempts: i64,
    pub scheduled_at: SystemTime,
    pub last_error: String,
    pub last_diagnostic: String,
    pub requeued: bool,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

const JOB_COLUMNS: &str = "id, kind, unique_key, priority, payload, result, state, attempts,
	max_attempts, scheduled_at, last_error, last_diagnostic, requeued, created_at, updated_at";

fn stored_time(text: &str) -> SystemTime {
    parse_store_time(text).unwrap_or_else(golang::zero_time)
}

pub(crate) fn upsert_job(conn: &Connection, rec: &JobRecord) -> Result<()> {
    let query = format!(
        "INSERT INTO jobs ({JOB_COLUMNS})
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT(id) DO UPDATE SET
		   kind=excluded.kind,
		   unique_key=excluded.unique_key,
		   priority=excluded.priority,
		   payload=excluded.payload,
		   result=excluded.result,
		   state=excluded.state,
		   attempts=excluded.attempts,
		   max_attempts=excluded.max_attempts,
		   scheduled_at=excluded.scheduled_at,
		   last_error=excluded.last_error,
		   last_diagnostic=excluded.last_diagnostic,
		   requeued=excluded.requeued,
		   created_at=excluded.created_at,
		   updated_at=excluded.updated_at"
    );
    let args = params![
        rec.id,
        rec.kind,
        rec.unique_key,
        rec.priority,
        rec.payload,
        rec.result,
        rec.state,
        rec.attempts,
        rec.max_attempts,
        golang::sortable(rec.scheduled_at),
        rec.last_error,
        rec.last_diagnostic,
        i64::from(rec.requeued),
        golang::sortable(rec.created_at),
        golang::sortable(rec.updated_at),
    ];
    conn.exec(&query, args)
        .doing(|| format!("store: upsert job {}", rec.id))?;
    Ok(())
}

fn job_row(row: &Row) -> rusqlite::Result<JobRecord> {
    let requeued: i64 = row.get(12)?;
    Ok(JobRecord {
        id: row.get(0)?,
        kind: row.get(1)?,
        unique_key: row.get(2)?,
        priority: row.get(3)?,
        payload: row.get(4)?,
        result: row.get(5)?,
        state: row.get(6)?,
        attempts: row.get(7)?,
        max_attempts: row.get(8)?,
        scheduled_at: stored_time(&row.get::<String>(9)?),
        last_error: row.get(10)?,
        last_diagnostic: row.get(11)?,
        requeued: requeued != 0,
        created_at: stored_time(&row.get::<String>(13)?),
        updated_at: stored_time(&row.get::<String>(14)?),
    })
}

fn collect_job_rows(
    conn: &Connection,
    query: &str,
    args: impl Params,
    what: &str,
) -> Result<Vec<JobRecord>> {
    let mut statement = conn
        .prepare_cached(query)
        .doing(|| format!("store: {what}"))?;
    let rows = statement
        .query_map(args, |row| job_row(&Row::of(row)))
        .doing(|| format!("store: {what}"))?;
    rows.collect::<rusqlite::Result<_>>()
        .doing(|| format!("store: scan job ({what})"))
}

/// None for an empty key.
pub(crate) fn find_job(conn: &Connection, which: &Which) -> Result<Option<JobRecord>> {
    let found = match which {
        Which::Id(id) => {
            let query = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?");
            conn.one(&query, [id], job_row)
        }
        Which::Key { unique_key, .. } if unique_key.is_empty() => return Ok(None),
        Which::Key { kind, unique_key } => {
            let query = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE kind = ? AND unique_key = ?");
            conn.one(&query, [kind, unique_key], job_row)
        }
    };
    found.optional().doing(|| match which {
        Which::Id(id) => format!("store: get job {id}"),
        Which::Key { kind, unique_key } => format!("store: get job {kind}/{unique_key}"),
    })
}

/// Saves what the change makes of a job, or leaves it for None. The caller's transaction holds both.
pub(crate) fn change_job(
    conn: &Connection,
    which: &Which,
    change: impl FnOnce(Option<JobRecord>) -> std::result::Result<Option<JobRecord>, String>,
) -> Result<Option<JobRecord>> {
    let changed = change(find_job(conn, which)?).map_err(StoreError::new)?;
    if let Some(changed) = &changed {
        upsert_job(conn, changed)?;
    }
    Ok(changed)
}

fn of_kinds(kinds: Option<&[String]>) -> Result<(&'static str, Option<String>)> {
    let Some(kinds) = kinds else {
        return Ok(("", None));
    };
    let names = golang::json(&kinds)?;
    Ok((" AND kind IN (SELECT value FROM json_each(?))", Some(names)))
}

impl Store {
    pub async fn job(&self, which: Which) -> Result<Option<JobRecord>> {
        self.0
            .unlocked_read(move |home| find_job(home, &which))
            .await
    }

    /// Reads a job and saves what the change makes of it in one transaction. None when the change leaves it.
    pub async fn change_job(
        &self,
        which: Which,
        change: impl FnOnce(Option<JobRecord>) -> std::result::Result<Option<JobRecord>, String>
        + Send
        + 'static,
    ) -> Result<Option<JobRecord>> {
        self.0
            .unlocked_write(move |files| {
                let tx = files.begin()?;
                let changed = change_job(&tx, &which, change)?;
                tx.commit()?;
                Ok(changed)
            })
            .await
    }

    /// Changes every running job in one transaction, and returns how many.
    pub async fn change_running_jobs(
        &self,
        mut change: impl FnMut(JobRecord) -> JobRecord + Send + 'static,
    ) -> Result<usize> {
        self.0
            .unlocked_write(move |files| {
                let tx = files.begin()?;
                let query = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE state = 'running'");
                let running = collect_job_rows(&tx, &query, [], "running jobs")?;
                let count = running.len();
                for job in running {
                    upsert_job(&tx, &change(job))?;
                }
                tx.commit()?;
                Ok(count)
            })
            .await
    }

    pub async fn delete_job(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.0
            .unlocked_write(move |files| {
                let deleted = files.home().exec("DELETE FROM jobs WHERE id = ?", [&id]);
                deleted.doing(|| format!("store: delete job {id}"))?;
                Ok(())
            })
            .await
    }

    pub async fn jobs(&self) -> Result<Vec<JobRecord>> {
        self.0
            .unlocked_read(|home| {
                let query = format!("SELECT {JOB_COLUMNS} FROM jobs ORDER BY updated_at DESC");
                collect_job_rows(home, &query, [], "list jobs")
            })
            .await
    }

    /// The jobs that may run at `now`, of the named kinds or, without them, of all, the most urgent first.
    pub async fn eligible_jobs(
        &self,
        now: SystemTime,
        limit: i64,
        kinds: Option<&[String]>,
    ) -> Result<Vec<JobRecord>> {
        let kinds = kinds.map(<[String]>::to_vec);
        self.0
            .unlocked_read(move |home| {
                let (filter, names) = of_kinds(kinds.as_deref())?;
                let mut args = vec![rusqlite::types::Value::from(golang::sortable(now))];
                args.extend(names.map(rusqlite::types::Value::from));
                args.push(limit.into());
                let query = format!(
                    "SELECT {JOB_COLUMNS} FROM jobs
		 WHERE state IN ('queued', 'failed') AND scheduled_at <= ?{filter}
		 ORDER BY priority DESC, scheduled_at ASC, created_at ASC LIMIT ?"
                );
                let args = rusqlite::params_from_iter(args);
                collect_job_rows(home, &query, args, "eligible jobs")
            })
            .await
    }

    pub async fn next_scheduled_job(&self, kinds: Option<&[String]>) -> Result<Option<SystemTime>> {
        let kinds = kinds.map(<[String]>::to_vec);
        self.0
            .unlocked_read(move |home| {
                let (filter, names) = of_kinds(kinds.as_deref())?;
                let query = format!(
                    "SELECT MIN(scheduled_at) FROM jobs WHERE state IN ('queued', 'failed'){filter}"
                );
                let next: rusqlite::Result<Option<String>> =
                    home.value(&query, rusqlite::params_from_iter(names));
                let next = next.doing(|| "store: next scheduled job")?;
                Ok(next.map(|next| stored_time(&next)))
            })
            .await
    }

    pub async fn trim_done_jobs(&self, cutoff: SystemTime) -> Result<usize> {
        self.0
            .unlocked_write(move |files| {
                let query = "DELETE FROM jobs WHERE state='done' AND updated_at < ?";
                let trimmed = files.home().exec(query, [golang::sortable(cutoff)]);
                trimmed.doing(|| "store: trim done jobs")
            })
            .await
    }
}
