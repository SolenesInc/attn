use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::who::Address;
use attn_protocol::{SessionID, SessionState};
use attn_rt::bus::Event;
use attn_rt::docstore::{Collection, FieldType, field_column};
use attn_rt::golang::{self, quote};
use rusqlite::{Connection, OptionalExtension, Params, params, params_from_iter};

use crate::bus;
use crate::error::{Doing, Result, StoreError};
use crate::files::Files;
use crate::pull_request_watches::clear_unread_pull_request_items;
use crate::sql::{Row, Sql};
use crate::store::Store;

/// A pull request that a session made or works on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionPullRequestRecord {
    pub session_id: SessionID,
    pub pr_id: String,
    pub repository: String,
    pub number: i64,
    pub url: String,
    pub created_at: String,
    pub status: SessionPullRequestStatus,
    pub status_fetched_at: String,
    pub last_activity_at: String,
    pub status_checked_at: String,
}

/// What GitHub says of a pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionPullRequestStatus {
    pub title: String,
    pub draft: bool,
    pub state: String,
    pub ci_status: String,
    pub review_status: String,
    pub mergeable_state: String,
    pub head_sha: String,
    pub head_branch: String,
}

macro_rules! record_columns {
    () => {
        "session_id, pr_id, repository, number, url, created_at, title, draft,
	state, ci_status, review_status, mergeable_state, head_sha, head_branch, status_fetched_at, last_activity_at,
	status_checked_at"
    };
}
pub(crate) const RECORD_COLUMNS: &str = record_columns!();
const RECORDS: &str = concat!(
    "SELECT ",
    record_columns!(),
    "\n\t\tFROM session_pull_requests"
);
const NEWEST_FIRST: &str = "ORDER BY created_at DESC, rowid DESC";

fn record(row: &Row) -> rusqlite::Result<SessionPullRequestRecord> {
    record_at(row, 0)
}

pub(crate) fn record_at(row: &Row, first: usize) -> rusqlite::Result<SessionPullRequestRecord> {
    let text = |column| row.get::<String>(first + column);
    Ok(SessionPullRequestRecord {
        session_id: row.scalar(first)?,
        pr_id: text(1)?,
        repository: text(2)?,
        number: row.get(first + 3)?,
        url: text(4)?,
        created_at: text(5)?,
        status: SessionPullRequestStatus {
            title: text(6)?,
            draft: row.get(first + 7)?,
            state: text(8)?,
            ci_status: text(9)?,
            review_status: text(10)?,
            mergeable_state: text(11)?,
            head_sha: text(12)?,
            head_branch: text(13)?,
        },
        status_fetched_at: text(14)?,
        last_activity_at: text(15)?,
        status_checked_at: text(16)?,
    })
}

pub(crate) fn insert(
    conn: &Connection,
    rec: &SessionPullRequestRecord,
    now: SystemTime,
) -> Result<bool> {
    let stamp = golang::rfc3339_nano_local(now);
    let inserted = conn.exec(
        "INSERT OR IGNORE INTO session_pull_requests
			(session_id, pr_id, repository, number, url, created_at, state, last_activity_at)
		VALUES (?, ?, ?, ?, ?, ?, 'open', ?)",
        params![
            rec.session_id.as_str(),
            rec.pr_id,
            rec.repository,
            rec.number,
            rec.url,
            stamp,
            stamp
        ],
    )?;
    Ok(inserted > 0)
}

impl Store {
    /// Records that the pull request is the session's, with the names and the url of `rec`. False, and no facts, when it
    /// was recorded already.
    pub async fn record_session_pull_request(
        &self,
        rec: SessionPullRequestRecord,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let record = move |files: &mut Files| {
            if facts.is_empty() {
                return insert(files.home(), &rec, now);
            }
            let tx = files.begin()?;
            let recorded = insert(&tx, &rec, now)?;
            if recorded {
                bus::append(&tx, &facts, now)?;
            }
            tx.commit()?;
            Ok(recorded)
        };
        self.0.locked(record).await
    }

    async fn listed(
        &self,
        query: String,
        params: impl Params + Send + 'static,
    ) -> Vec<SessionPullRequestRecord> {
        let read = move |files: &Files| Ok(files.home().all(&query, params, record)?);
        self.0
            .or_log("list session pull requests", self.0.read(read).await)
    }

    /// The newest first.
    pub async fn session_pull_requests(&self, session_id: &str) -> Vec<SessionPullRequestRecord> {
        let query = format!("{RECORDS} WHERE session_id = ? {NEWEST_FIRST}");
        self.listed(query, [session_id.to_string()]).await
    }

    /// Those of each session, the newest first. A session without any has no entry.
    pub async fn session_pull_requests_of(
        &self,
        ids: Vec<SessionID>,
    ) -> HashMap<SessionID, Vec<SessionPullRequestRecord>> {
        let mut of: HashMap<SessionID, Vec<SessionPullRequestRecord>> = HashMap::new();
        if ids.is_empty() {
            return of;
        }
        let read = move |files: &Files| {
            let places = vec!["?"; ids.len()].join(", ");
            let query = format!("{RECORDS} WHERE session_id IN ({places}) {NEWEST_FIRST}");
            Ok(files.home().all(
                &query,
                params_from_iter(ids.iter().map(SessionID::as_str)),
                record,
            )?)
        };
        for rec in self.0.read(read).await.unwrap_or_default() {
            of.entry(rec.session_id.clone()).or_default().push(rec);
        }
        of
    }

    /// Those that are neither merged nor closed.
    pub async fn open_session_pull_requests(&self) -> Vec<SessionPullRequestRecord> {
        let query = format!("{RECORDS} WHERE state NOT IN ('merged', 'closed') {NEWEST_FIRST}");
        self.listed(query, []).await
    }

    /// The open ones of a session that runs, and those that a document of the collection names in the field.
    pub async fn open_session_pull_requests_referenced_by(
        &self,
        documents: &Collection,
        field: &str,
    ) -> Result<Vec<SessionPullRequestRecord>> {
        let of = documents.schema.target();
        let declared = documents.schema.fields.iter().find(|f| f.name == field);
        let Some(declared) = declared else {
            return Err(StoreError::new(format!(
                "store: {of} has no field {}",
                quote(field)
            )));
        };
        if declared.r#type != FieldType::String {
            return Err(StoreError::new(format!(
                "store: {of} field {} is {}, want string",
                quote(field),
                declared.r#type.name()
            )));
        }
        let query = format!(
            "{RECORDS}
		WHERE state NOT IN ('merged', 'closed')
		AND (
			EXISTS (
				SELECT 1 FROM sessions_with_runtime AS sessions
				WHERE sessions.id = session_pull_requests.session_id
				AND sessions.closed_at = ''
				AND sessions.state != ?
			)
			OR EXISTS (
				SELECT 1 FROM {}
				WHERE \"{}\" = session_pull_requests.pr_id
			)
		)
		{NEWEST_FIRST}",
            documents.table(),
            field_column(field)
        );
        let read = move |files: &Files| {
            files
                .home()
                .all(&query, [SessionState::Recoverable.as_str()], record)
                .doing(|| "store: selecting refreshable session pull requests")
        };
        self.0.read(read).await
    }

    /// The record of the pull request whose status is the newest.
    pub async fn session_pull_request(&self, pr_id: &str) -> Option<SessionPullRequestRecord> {
        let pr_id = pr_id.to_string();
        let read = move |files: &Files| {
            let query = format!(
                "{RECORDS} WHERE pr_id = ?
		ORDER BY status_fetched_at DESC, last_activity_at DESC, rowid DESC
		LIMIT 1"
            );
            Ok(files.home().one(&query, [&pr_id], record)?)
        };
        self.0.read(read).await.ok()
    }

    /// Writes the status to the record of every session.
    pub async fn update_session_pull_request_status(
        &self,
        pr_id: &str,
        status: SessionPullRequestStatus,
        at: SystemTime,
    ) -> Result<()> {
        self.write_status("", pr_id, status, at).await
    }

    /// The same, but not for a session whose watch of the pull request writes its status.
    pub async fn update_unwatched_session_pull_request_status(
        &self,
        pr_id: &str,
        status: SessionPullRequestStatus,
        at: SystemTime,
    ) -> Result<()> {
        let unwatched = " AND NOT EXISTS (
			SELECT 1 FROM pull_request_watches AS watch
			WHERE watch.session_id = pr.session_id AND watch.pr_id = pr.pr_id
		)";
        self.write_status(unwatched, pr_id, status, at).await
    }

    async fn write_status(
        &self,
        only: &'static str,
        pr_id: &str,
        status: SessionPullRequestStatus,
        at: SystemTime,
    ) -> Result<()> {
        let pr_id = pr_id.to_string();
        let write = move |files: &mut Files| {
            let stamp = golang::rfc3339_nano_local(at);
            files.home().exec(
                &format!(
                    "UPDATE session_pull_requests AS pr
		SET title = ?, draft = ?, state = ?, ci_status = ?, review_status = ?,
			mergeable_state = ?, head_sha = ?, head_branch = ?,
			status_fetched_at = ?, status_checked_at = ?
		WHERE pr_id = ?{only}"
                ),
                params![
                    status.title,
                    status.draft,
                    status.state,
                    status.ci_status,
                    status.review_status,
                    status.mergeable_state,
                    status.head_sha,
                    status.head_branch,
                    stamp,
                    stamp,
                    pr_id
                ],
            )?;
            Ok(())
        };
        self.0.locked(write).await
    }

    /// GitHub was asked, also when it gave no status.
    pub async fn mark_session_pull_request_checked(
        &self,
        pr_id: &str,
        at: SystemTime,
    ) -> Result<()> {
        let query = "UPDATE session_pull_requests SET status_checked_at = ? WHERE pr_id = ?";
        self.stamp_pull_request(query, pr_id, at).await
    }

    pub async fn touch_session_pull_request_activity(
        &self,
        pr_id: &str,
        at: SystemTime,
    ) -> Result<()> {
        let query = "UPDATE session_pull_requests SET last_activity_at = ? WHERE pr_id = ?";
        self.stamp_pull_request(query, pr_id, at).await
    }

    async fn stamp_pull_request(
        &self,
        query: &'static str,
        pr_id: &str,
        at: SystemTime,
    ) -> Result<()> {
        let pr_id = pr_id.to_string();
        let stamp = move |files: &mut Files| {
            let stamp = golang::rfc3339_nano_local(at);
            files.home().exec(query, [&stamp, &pr_id])?;
            Ok(())
        };
        self.0.locked(stamp).await
    }

    /// Ends the watch of `to` and takes the pull request from the session, and from the one that the watch is for, unless
    /// another watch is left. The answer are the sessions that lost it, or None when nothing was there to forget.
    pub async fn forget_session_pull_request(
        &self,
        session_id: &str,
        to: &Address,
        pr_id: &str,
    ) -> Result<Option<Vec<SessionID>>> {
        let (session_id, to, pr_id) = (session_id.to_string(), to.to_string(), pr_id.to_string());
        let forget = move |files: &mut Files| {
            let tx = files.begin()?;
            clear_unread_pull_request_items(&tx, &to, &pr_id)?;
            let watched: Option<SessionID> = tx
                .scalar_value(
                    "SELECT session_id FROM pull_request_watches WHERE address=? AND pr_id=?",
                    [&to, &pr_id],
                )
                .optional()?;
            let owner = watched.map_or_else(|| session_id.clone(), SessionID::into_inner);
            let watches = tx.exec(
                "DELETE FROM pull_request_watches WHERE address=? AND pr_id=?",
                [&to, &pr_id],
            )?;
            let forgotten: Vec<SessionID> = tx.scalar_column(
                "DELETE FROM session_pull_requests WHERE session_id IN (?,?) AND pr_id=? AND NOT EXISTS(SELECT 1 FROM pull_request_watches WHERE session_id=session_pull_requests.session_id AND pr_id=session_pull_requests.pr_id) RETURNING session_id",
                [&owner, &session_id, &pr_id],
            )?;
            if forgotten.is_empty() && watches == 0 {
                return Ok(None);
            }
            tx.commit()?;
            Ok(Some(forgotten))
        };
        self.0.locked(forget).await
    }
}
