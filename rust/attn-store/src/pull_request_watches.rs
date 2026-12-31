use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::who::Address;
use attn_garden::inbox;
use attn_git::prreadiness::{Cursor, Evaluation, Mode, preserve_feedback_cursor, validate_config};
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::golang::{self, text::equal_fold};
use rusqlite::{Connection, OptionalExtension, ToSql, params};

use crate::error::{Result, StoreError};
use crate::inbox::put_inbox;
use crate::session_pull_requests::{
    RECORD_COLUMNS, SessionPullRequestRecord, SessionPullRequestStatus, insert, record_at,
};
use crate::sql::{Row, Sql};
use crate::store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestWatch {
    pub to: Address,
    pub session_id: SessionID,
    pub pr_id: String,
    pub mode: Mode,
    pub reviewer: String,
    pub created_at: String,
    pub cursor: Cursor,
    pub last_error: String,
    pub feedback_error: String,
    pub outage_active: bool,
    pub readiness_state: String,
    pub readiness_reason: String,
    pub settling_until: String,
    pub last_checked_at: String,
}

impl PullRequestWatch {
    /// How the watch is doing and why, both empty before its first look.
    pub fn health(&self) -> (&'static str, String) {
        if !self.last_error.is_empty() {
            ("delayed", self.last_error.clone())
        } else if !self.feedback_error.is_empty() {
            ("delayed", format!("feedback: {}", self.feedback_error))
        } else if !self.readiness_state.is_empty() {
            ("current", String::new())
        } else {
            ("", String::new())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedPullRequest {
    pub watch: PullRequestWatch,
    pub record: SessionPullRequestRecord,
}

/// What one look at a watched pull request found. It is for the watch that has this mode, reviewer and creation time.
#[derive(Debug, Clone)]
pub struct PullRequestWatchReconcile {
    pub to: Address,
    pub session_id: SessionID,
    pub pr_id: String,
    pub created_at: String,
    pub mode: Mode,
    pub reviewer: String,
    pub cursor: Cursor,
    pub status: SessionPullRequestStatus,
    pub evaluation: Evaluation,
    pub feedback_error: String,
    pub clear_action: bool,
    pub terminal: bool,
    pub mailbox_items: Vec<inbox::Item>,
    pub at: SystemTime,
}

const PULL_REQUEST_WATCH_COLUMNS: &str = "address, session_id, pr_id, mode, reviewer, created_at,
	cursor_json, last_error, feedback_error, outage_active,
	readiness_state, readiness_reason, settling_until, last_checked_at";

const PULL_REQUEST_WATCH_COLUMN_COUNT: usize = 14;

pub fn pull_request_watch_coalesce_key(pr_id: &str) -> String {
    format!("pull-request-watch:{pr_id}")
}

pub fn pull_request_watch_outage_coalesce_key(pr_id: &str) -> String {
    format!("pull-request-outage:{pr_id}")
}

pub(crate) fn clear_unread_pull_request_items(
    tx: &Connection,
    address: &str,
    pr_id: &str,
) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_items
		WHERE address=? AND kind=? AND source_id=? AND read_at=''",
        params![address, inbox::NOTICE, pr_id],
    )?;
    Ok(())
}

fn clear_unread_pull_request_state_items(tx: &Connection, to: &Address, pr_id: &str) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_items
		WHERE address=? AND kind=? AND source_id=? AND read_at=''
			AND coalesce_key IN (?, ?)",
        params![
            to,
            inbox::NOTICE,
            pr_id,
            pull_request_watch_coalesce_key(pr_id),
            pull_request_watch_outage_coalesce_key(pr_id)
        ],
    )?;
    Ok(())
}

fn qualified_columns(table: &str, columns: &str) -> String {
    let names = columns.split(',');
    let names: Vec<String> = names
        .map(|name| format!("{table}.{}", name.trim()))
        .collect();
    names.join(", ")
}

struct StoredWatch {
    address: String,
    session_id: SessionID,
    pr_id: String,
    mode: String,
    reviewer: String,
    created_at: String,
    cursor_json: String,
    last_error: String,
    feedback_error: String,
    outage_active: bool,
    readiness_state: String,
    readiness_reason: String,
    settling_until: String,
    last_checked_at: String,
}

fn stored_watch(row: &Row) -> rusqlite::Result<StoredWatch> {
    Ok(StoredWatch {
        address: row.get(0)?,
        session_id: row.scalar(1)?,
        pr_id: row.get(2)?,
        mode: row.get(3)?,
        reviewer: row.get(4)?,
        created_at: row.get(5)?,
        cursor_json: row.get(6)?,
        last_error: row.get(7)?,
        feedback_error: row.get(8)?,
        outage_active: row.get(9)?,
        readiness_state: row.get(10)?,
        readiness_reason: row.get(11)?,
        settling_until: row.get(12)?,
        last_checked_at: row.get(13)?,
    })
}

fn decode_cursor(json: &str) -> serde_json::Result<Cursor> {
    Ok(serde_json::from_str::<Option<Cursor>>(json)?.unwrap_or_default())
}

impl StoredWatch {
    fn decode(self) -> Result<PullRequestWatch> {
        Ok(PullRequestWatch {
            to: Address::parse(&self.address)?,
            session_id: self.session_id,
            pr_id: self.pr_id,
            mode: Mode::stored(&self.mode),
            reviewer: self.reviewer,
            created_at: self.created_at,
            cursor: decode_cursor(&self.cursor_json)?,
            last_error: self.last_error,
            feedback_error: self.feedback_error,
            outage_active: self.outage_active,
            readiness_state: self.readiness_state,
            readiness_reason: self.readiness_reason,
            settling_until: self.settling_until,
            last_checked_at: self.last_checked_at,
        })
    }
}

fn same_watch(stored: (&str, &str, &str), mode: &Mode, reviewer: &str, created_at: &str) -> bool {
    let (stored_mode, stored_reviewer, stored_created_at) = stored;
    stored_mode == mode.as_str()
        && equal_fold(stored_reviewer, reviewer)
        && stored_created_at == created_at
}

fn no_rows() -> StoreError {
    rusqlite::Error::QueryReturnedNoRows.into()
}

impl Store {
    /// Whether the session's pull request is new, and whether the watch is new or changed.
    pub async fn watch_pull_request(
        &self,
        rec: SessionPullRequestRecord,
        to: Address,
        mode: Mode,
        reviewer: &str,
        at: SystemTime,
        recorded_facts: Vec<Event>,
    ) -> Result<(bool, bool)> {
        validate_config(&mode, reviewer).map_err(|err| StoreError::new(err.to_string()))?;
        let reviewer = reviewer.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let recorded = insert(&tx, &rec, at)?;
                let query = "SELECT mode, reviewer, cursor_json FROM pull_request_watches WHERE address=? AND pr_id=?";
                let current = tx
                    .one(query, params![to, rec.pr_id], |row| {
                        Ok((
                            row.get::<String>(0)?,
                            row.get::<String>(1)?,
                            row.get::<String>(2)?,
                        ))
                    })
                    .optional()?;
                let mut cursor = Cursor::default();
                if let Some((current_mode, current_reviewer, cursor_json)) = current {
                    if current_mode == mode.as_str() && equal_fold(&current_reviewer, &reviewer) {
                        if recorded {
                            files.append_home_facts(&recorded_facts)?;
                        }
                        tx.commit()?;
                        return Ok((recorded, false));
                    }
                    if let Ok(existing) = decode_cursor(&cursor_json) {
                        cursor = preserve_feedback_cursor(&existing);
                    }
                }
                let encoded = golang::json(&cursor)?;
                let stamp = golang::sortable(at);
                tx.exec(
                    "
		INSERT INTO pull_request_watches(address,session_id,pr_id,mode,reviewer,created_at,cursor_json)
		VALUES(?,?,?,?,?,?,?)
		ON CONFLICT(address,pr_id) DO UPDATE SET
			mode=excluded.mode, reviewer=excluded.reviewer, created_at=excluded.created_at,
			cursor_json=excluded.cursor_json, last_error='', feedback_error='', outage_active=0,
			readiness_state='', readiness_reason='', settling_until='', last_checked_at=''
	",
                    params![to, rec.session_id.as_str(), rec.pr_id, mode.as_str(), reviewer.trim(), stamp, encoded],
                )?;
                clear_unread_pull_request_state_items(&tx, &to, &rec.pr_id)?;
                tx.exec(
                    "
		UPDATE session_pull_requests SET status_checked_at=''
		WHERE session_id=(SELECT session_id FROM pull_request_watches WHERE address=? AND pr_id=?) AND pr_id=?
	",
                    params![to, rec.pr_id, rec.pr_id],
                )?;
                tx.commit()?;
                Ok((recorded, true))
            })
            .await
    }

    /// False when there is no such watch.
    pub async fn stop_pull_request_watch(&self, to: Address, pr_id: &str) -> Result<bool> {
        let pr_id = pr_id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                clear_unread_pull_request_items(&tx, &to.to_string(), &pr_id)?;
                let query = "DELETE FROM pull_request_watches WHERE address=? AND pr_id=?";
                if tx.exec(query, params![to, pr_id])? == 0 {
                    return Ok(false);
                }
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    /// Hands the watch and its unread notices to another address. A watch that is there already stays as it is.
    pub async fn move_pull_request_watch(
        &self,
        from: Address,
        to: Address,
        pr_id: &str,
    ) -> Result<bool> {
        let pr_id = pr_id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let target_exists: bool = tx.value(
                    "SELECT EXISTS(SELECT 1 FROM pull_request_watches WHERE address=? AND pr_id=?)",
                    params![to, pr_id],
                )?;
                let moved = if target_exists {
                    let query = "DELETE FROM pull_request_watches WHERE address=? AND pr_id=?";
                    tx.exec(query, params![from, pr_id])?
                } else {
                    let query = "UPDATE pull_request_watches SET address=? WHERE address=? AND pr_id=?";
                    tx.exec(query, params![to, from, pr_id])?
                };
                if moved == 0 {
                    return Ok(false);
                }
                tx.exec(
                    "
		DELETE FROM inbox_items
		WHERE address=? AND kind=? AND source_id=? AND read_at='' AND coalesce_key != ''
			AND coalesce_key IN (SELECT coalesce_key FROM inbox_items WHERE address=? AND kind=? AND read_at='' AND coalesce_key != '')
	",
                    params![from, inbox::NOTICE, pr_id, to, inbox::NOTICE],
                )?;
                tx.exec(
                    "
		UPDATE inbox_items SET address=? WHERE address=? AND kind=? AND source_id=? AND read_at=''
	",
                    params![to, from, inbox::NOTICE, pr_id],
                )?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    /// Every watch of every profile. Empty when one of them does not read.
    pub async fn pull_request_watches(&self) -> Vec<PullRequestWatch> {
        let watches = self.0.read(|files| {
            let query = format!(
                "SELECT {PULL_REQUEST_WATCH_COLUMNS} FROM pull_request_watches ORDER BY pr_id, created_at, session_id"
            );
            let rows = files.home().all(&query, [], stored_watch)?;
            rows.into_iter().map(StoredWatch::decode).collect()
        });
        watches.await.unwrap_or_default()
    }

    pub async fn pull_request_watch(&self, to: Address, pr_id: &str) -> Option<PullRequestWatch> {
        let pr_id = pr_id.to_string();
        let watch = self.0.read(move |files| {
            let query = format!(
                "SELECT {PULL_REQUEST_WATCH_COLUMNS} FROM pull_request_watches WHERE address=? AND pr_id=?"
            );
            files.home().one(&query, params![to, pr_id], stored_watch)?.decode()
        });
        watch.await.ok()
    }

    pub async fn pull_request_watches_to(&self, to: Address) -> Result<Vec<WatchedPullRequest>> {
        let args = vec![to.to_string()];
        self.watched_pull_requests("w.address=?", args).await
    }

    /// By seed, the watches of each seed that waits.
    pub async fn pull_request_watches_to_waiting_seeds(
        &self,
    ) -> Result<HashMap<String, Vec<WatchedPullRequest>>> {
        let waiting = "w.address IN (SELECT 'seed:' || seed_id FROM seed_waits WHERE ended = '')";
        let watched = self.watched_pull_requests(waiting, Vec::new()).await?;
        let mut by_seed: HashMap<String, Vec<WatchedPullRequest>> = HashMap::new();
        for w in watched {
            let seed = w.watch.to.as_tender_of().unwrap_or_default().to_string();
            by_seed.entry(seed).or_default().push(w);
        }
        Ok(by_seed)
    }

    async fn watched_pull_requests(
        &self,
        filter: &'static str,
        args: Vec<String>,
    ) -> Result<Vec<WatchedPullRequest>> {
        self.0
            .read(move |files| {
                let watch_columns = qualified_columns("w", PULL_REQUEST_WATCH_COLUMNS);
                let record_columns = qualified_columns("pr", RECORD_COLUMNS);
                let query = format!(
                    "
		SELECT {watch_columns}, {record_columns}
		FROM pull_request_watches w
		JOIN session_pull_requests pr ON pr.session_id=w.session_id AND pr.pr_id=w.pr_id
		WHERE {filter}
		ORDER BY w.created_at, w.pr_id"
                );
                let args = rusqlite::params_from_iter(args);
                let rows = files.home().all(&query, args, |row| {
                    let record = record_at(row, PULL_REQUEST_WATCH_COLUMN_COUNT)?;
                    Ok((stored_watch(row)?, record))
                })?;
                rows.into_iter()
                    .map(|(watch, record)| {
                        let watch = watch.decode()?;
                        Ok(WatchedPullRequest { watch, record })
                    })
                    .collect()
            })
            .await
    }

    /// The pull requests that somebody watches. Empty when they do not read.
    pub async fn watched_session_pull_requests(&self) -> Vec<SessionPullRequestRecord> {
        let watched = self.0.read(move |files| {
            let query = format!(
                "
		SELECT {} FROM session_pull_requests pr
		WHERE EXISTS(SELECT 1 FROM pull_request_watches w WHERE w.session_id=pr.session_id AND w.pr_id=pr.pr_id)
		ORDER BY pr.created_at DESC, pr.rowid DESC",
                RECORD_COLUMNS
            );
            Ok(files.home().all(&query, [], |row| record_at(row, 0))?)
        });
        watched.await.unwrap_or_default()
    }

    /// The sessions of every profile that have the pull request.
    pub async fn session_pull_request_session_ids(&self, pr_id: &str) -> Result<Vec<String>> {
        let pr_id = pr_id.to_string();
        self.0
            .read(move |files| {
                let query = "SELECT session_id FROM session_pull_requests WHERE pr_id=? ORDER BY session_id";
                Ok(files.home().column(query, [pr_id])?)
            })
            .await
    }

    /// Writes down a look, and returns the items it put and whether what a screen shows of the watch changed.
    pub async fn reconcile_pull_request_watch(
        &self,
        update: PullRequestWatchReconcile,
    ) -> Result<(Vec<inbox::Item>, bool)> {
        self.0
            .locked(move |files| {
                let encoded = golang::json(&update.cursor)?;
                let tx = files.begin()?;
                let (to, pr_id): (&dyn ToSql, &str) = (&update.to, &update.pr_id);
                let query = "
		SELECT mode, reviewer, created_at, readiness_state, readiness_reason, settling_until, last_error, feedback_error
		FROM pull_request_watches WHERE address=? AND pr_id=?
	";
                let previous: [String; 8] = tx.one(query, params![to, pr_id], |row| {
                    Ok([
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ])
                })?;
                let [mode, reviewer, created_at, readiness_state, readiness_reason, settling_until, last_error, feedback_error] =
                    previous;
                let stored = (mode.as_str(), reviewer.as_str(), created_at.as_str());
                if !same_watch(stored, &update.mode, &update.reviewer, &update.created_at) {
                    return Err(no_rows());
                }
                let stamp = golang::sortable(update.at);
                let settling = update.evaluation.settling_until.map(golang::sortable);
                let settling = settling.unwrap_or_default();
                let query = "
		SELECT title, draft, state, ci_status, review_status, mergeable_state, head_sha, head_branch
		FROM session_pull_requests WHERE session_id=? AND pr_id=?
	";
                let previous_status = tx.one(query, params![update.session_id.as_str(), pr_id], |row| {
                    Ok(SessionPullRequestStatus {
                        title: row.get(0)?,
                        draft: row.get(1)?,
                        state: row.get(2)?,
                        ci_status: row.get(3)?,
                        review_status: row.get(4)?,
                        mergeable_state: row.get(5)?,
                        head_sha: row.get(6)?,
                        head_branch: row.get(7)?,
                    })
                })?;
                let status = &update.status;
                let evaluation = &update.evaluation;
                let projection_changed = previous_status != *status
                    || readiness_state != evaluation.state
                    || readiness_reason != evaluation.reason
                    || settling_until != settling
                    || !last_error.is_empty()
                    || feedback_error != update.feedback_error;
                let recovered = update.feedback_error.is_empty();
                tx.exec(
                    "
		UPDATE pull_request_watches SET cursor_json=?, last_error='', feedback_error=?,
			outage_active=CASE WHEN ? THEN 0 ELSE outage_active END,
			readiness_state=?, readiness_reason=?, settling_until=?, last_checked_at=?
		WHERE address=? AND pr_id=?
	",
                    params![encoded, update.feedback_error, recovered, evaluation.state, evaluation.reason, settling, stamp, to, pr_id],
                )?;
                tx.exec(
                    "
		UPDATE session_pull_requests SET title=?, draft=?, state=?, ci_status=?, review_status=?, mergeable_state=?,
			head_sha=?, head_branch=?, status_fetched_at=?, status_checked_at=?
		WHERE session_id=? AND pr_id=?
	",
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
                        update.session_id.as_str(),
                        pr_id
                    ],
                )?;
                let clear = "
			DELETE FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''
		";
                if recovered {
                    let key = pull_request_watch_outage_coalesce_key(pr_id);
                    tx.exec(clear, params![to, inbox::NOTICE, key])?;
                }
                if update.clear_action {
                    let key = pull_request_watch_coalesce_key(pr_id);
                    tx.exec(clear, params![to, inbox::NOTICE, key])?;
                }
                for item in &update.mailbox_items {
                    put_inbox(&tx, item, update.at)?;
                }
                if update.terminal {
                    let query = "DELETE FROM pull_request_watches WHERE address=? AND pr_id=?";
                    tx.exec(query, params![to, pr_id])?;
                }
                tx.commit()?;
                Ok((update.mailbox_items, projection_changed))
            })
            .await
    }

    /// Writes down that a look failed. The outage notice is put once for each outage, and returned when it is. The answer
    /// also says whether the failure reads differently from the one before.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn record_pull_request_watch_failure(
        &self,
        to: Address,
        session: &SessionID,
        pr_id: &str,
        created_at: &str,
        mode: Mode,
        reviewer: &str,
        message: &str,
        outage: Option<inbox::Item>,
        at: SystemTime,
    ) -> Result<(Option<inbox::Item>, bool)> {
        let (session, pr_id) = (session.clone(), pr_id.to_string());
        let (created_at, reviewer) = (created_at.to_string(), reviewer.to_string());
        let message = message.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let query = "SELECT mode, reviewer, created_at, outage_active, last_error FROM pull_request_watches WHERE address=? AND pr_id=?";
                let (current_mode, current_reviewer, current_created_at, active, previous_error) =
                    tx.one(query, params![to, pr_id], |row| {
                        Ok((
                            row.get::<String>(0)?,
                            row.get::<String>(1)?,
                            row.get::<String>(2)?,
                            row.get::<bool>(3)?,
                            row.get::<String>(4)?,
                        ))
                    })?;
                let stored = (
                    current_mode.as_str(),
                    current_reviewer.as_str(),
                    current_created_at.as_str(),
                );
                if !same_watch(stored, &mode, &reviewer, &created_at) {
                    return Err(no_rows());
                }
                let stamp = golang::sortable(at);
                tx.exec(
                    "UPDATE pull_request_watches SET last_error=?, outage_active=(outage_active OR ?), last_checked_at=? WHERE address=? AND pr_id=?",
                    params![message, outage.is_some(), stamp, to, pr_id],
                )?;
                tx.exec(
                    "UPDATE session_pull_requests SET status_checked_at=? WHERE session_id=? AND pr_id=?",
                    params![stamp, session.as_str(), pr_id],
                )?;
                let delivery = outage.filter(|_| !active);
                if let Some(item) = &delivery {
                    put_inbox(&tx, item, at)?;
                }
                tx.commit()?;
                Ok((delivery, previous_error != message))
            })
            .await
    }
}
