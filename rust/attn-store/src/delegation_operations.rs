use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::delegationprefs::Resolved;
use attn_foundation::who::Party;
use attn_machine::jobs::NewJob;
use attn_protocol::{
    DelegateResult, DelegationFailure, DelegationOperation, SessionDelegationRole, SessionID,
};
use attn_rt::{gojson, golang};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::watch;

use crate::delegation_preferences::read_delegation_preferences;
use crate::error::{Doing, Kind, Result, StoreError};
use crate::garden_nudges::scanned_who;
use crate::job_store::enqueue_in;
use crate::profiles::load_live_profile;
use crate::sql::{Row, Sql};
use crate::store::Store;

const ACCEPTED: &str = "accepted";
const PREPARING: &str = "preparing";
const FAILED: &str = "failed";

#[derive(Clone, Debug)]
pub struct DelegationOperationRecord {
    pub operation: DelegationOperation,
    pub resolved_preferences: String,
    pub request_json: String,
    pub worktree_owned: bool,
    pub worktree_token: String,
    pub chief_session_id: SessionID,
    pub base_commit: String,
    pub parent_seed_id: String,
    pub handoff_note_id: String,
    pub handover_seed_rev: i64,
    pub handover_tender: Option<Party>,
}

#[derive(Clone, Debug, Default)]
pub struct DelegationHandoverSnapshot {
    pub seed_rev: i64,
    pub tender: Option<Party>,
}

/// What the writes of an operation tell.
#[derive(Clone, Default)]
pub struct DelegationChanges(watch::Sender<()>);

impl DelegationChanges {
    /// Resolves at the first write of an operation that comes after this call.
    pub fn changed(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut changes = self.0.subscribe();
        async move {
            if changes.changed().await.is_err() {
                std::future::pending().await
            }
        }
    }

    pub fn notify(&self) {
        self.0.send_replace(());
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Claimed {
    #[serde(deserialize_with = "golang::zero_if_null")]
    profile_id: String,
}

fn reserved_request(request_id: &str) -> Result<()> {
    if request_id.starts_with("op-") {
        return Err(StoreError::new(
            "request id uses reserved operation prefix op-",
        ));
    }
    Ok(())
}

fn another_request() -> StoreError {
    StoreError::of(
        Kind::DelegationRequestConflict,
        "delegation request id already has different inputs",
    )
}

fn check_preferences(conn: &Connection, resolved: &str) -> Result<()> {
    let resolved = gojson::parse::<Option<Resolved>>(resolved.as_bytes())?.unwrap_or_default();
    let current = read_delegation_preferences(conn)?;
    if !current.enabled || current.revision != resolved.revision {
        return Err(StoreError::of(
            Kind::DelegationPreferencesConflict,
            attn_foundation::delegationprefs::CONFLICT,
        ));
    }
    Ok(())
}

fn record(row: &Row) -> rusqlite::Result<(DelegationOperationRecord, String, String)> {
    let seed_id: String = row.get(6)?;
    let directory: String = row.get(7)?;
    let branch: String = row.get(8)?;
    let worktree_path: String = row.get(12)?;
    let error: String = row.get(19)?;
    let mut failure_code: String = row.get(20)?;
    let mut operation = DelegationOperation {
        request_id: row.get(0)?,
        operation_id: row.get(1)?,
        state: attn_protocol::DelegationOperationState::from_wire(row.get::<String>(3)?),
        progress: row.get(4)?,
        session_id: row.scalar(5)?,
        created_at: row.get(22)?,
        updated_at: row.get(23)?,
        directory: Some(directory)
            .filter(|text| !text.is_empty())
            .map(Into::into),
        branch: Some(branch).filter(|text| !text.is_empty()),
        worktree_path: Some(worktree_path).filter(|text| !text.is_empty()),
        ..DelegationOperation::default()
    };
    if !error.is_empty() {
        if failure_code.is_empty() {
            failure_code = "delegation_failed".to_string();
        }
        operation.error = Some(error.clone());
        operation.failure = Some(DelegationFailure {
            code: failure_code,
            message: error,
        });
    }
    let record = DelegationOperationRecord {
        operation,
        request_json: row.get(2)?,
        base_commit: row.get(9)?,
        parent_seed_id: row.get(10)?,
        handoff_note_id: row.get(11)?,
        worktree_owned: row.get::<i64>(13)? == 1,
        worktree_token: row.get(14)?,
        chief_session_id: row.scalar(15)?,
        handover_seed_rev: row.get(16)?,
        handover_tender: scanned_who(row, 17, Party::parse)?,
        resolved_preferences: row.get(21)?,
    };
    Ok((record, seed_id, row.get(18)?))
}

fn get_delegation_operation(conn: &Connection, id: &str) -> Result<DelegationOperationRecord> {
    let query = "SELECT request_id, operation_id, request_json, state, progress,
		session_id, ticket_id, directory, branch, base_commit, parent_seed_id, handoff_note_id, worktree_path, worktree_owned, worktree_token, chief_session_id,
		handover_seed_rev, handover_tender, result_json, error, failure_code, resolved_preferences, created_at, updated_at
		FROM delegation_operations WHERE request_id = ? OR operation_id = ?";
    let (mut found, seed_id, result) = conn.one(query, [id, id], record)?;
    if !seed_id.is_empty() && request_uses_seed(&found.request_json) {
        found.operation.seed_id = Some(seed_id);
    }
    if !result.is_empty() {
        let result = gojson::parse::<Option<DelegateResult>>(result.as_bytes())
            .doing(|| "decode delegation result")?;
        found.operation.result = Some(result.unwrap_or_default());
    }
    Ok(found)
}

fn request_uses_seed(request_json: &str) -> bool {
    let request = gojson::parse::<Value>(request_json.as_bytes()).unwrap_or_default();
    request["assignment"]["kind"]
        .as_str()
        .is_some_and(|kind| !kind.is_empty())
}

fn delegation_failure_code(message: &str) -> &'static str {
    let says = |part: &str| message.contains(part);
    if says("retired implicit launch contract") {
        "legacy_request_requires_explicit_retry"
    } else if says("base ref") {
        "invalid_base_ref"
    } else if says("active Attn session")
        || says("worktree")
        || says("checkout")
        || says("branch mismatch")
        || says("local branch")
        || (says("branch \"") && says("already exists"))
    {
        "checkout_conflict"
    } else if says("seed") || says("handover") || says("holder") {
        "assignment_conflict"
    } else if says("spawn") || says("first turn") || says("exited") {
        "worker_launch_failed"
    } else {
        "delegation_failed"
    }
}

impl Store {
    /// The operation of this request id, and true when this call made it. A profile that is missing or deleted is
    /// refused.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn claim_delegation_operation_with_handover_snapshot(
        &self,
        request_id: &str,
        operation_id: &str,
        session_id: &SessionID,
        chief_session_id: &SessionID,
        seed_id: &str,
        request_json: &str,
        resolved_preferences: &str,
        base_commit: &str,
        parent_seed_id: &str,
        handover: DelegationHandoverSnapshot,
        now: SystemTime,
    ) -> Result<(DelegationOperationRecord, bool)> {
        reserved_request(request_id)?;
        let (request_id, operation_id) = (request_id.to_string(), operation_id.to_string());
        let (session_id, chief_session_id) = (session_id.clone(), chief_session_id.clone());
        let (seed_id, request_json) = (seed_id.to_string(), request_json.to_string());
        let resolved_preferences = resolved_preferences.to_string();
        let (base_commit, parent_seed_id) = (base_commit.to_string(), parent_seed_id.to_string());
        self.0
            .locked(move |files| {
                let home = files.home();
                match get_delegation_operation(home, &request_id) {
                    Ok(existing) if existing.request_json != request_json => {
                        return Err(another_request());
                    }
                    Ok(existing) => return Ok((existing, false)),
                    Err(err) if err.is(Kind::NoRows) => {}
                    Err(err) => return Err(err),
                }
                let claimed = gojson::parse::<Option<Claimed>>(request_json.as_bytes())?
                    .unwrap_or_default();
                if !claimed.profile_id.is_empty() {
                    load_live_profile(home, &claimed.profile_id)?;
                }
                if !resolved_preferences.is_empty() {
                    check_preferences(home, &resolved_preferences)?;
                }
                let stamp = golang::sortable(now);
                let tender = handover.tender.map(|tender| tender.to_string()).unwrap_or_default();
                let inserted = home.exec(
                    "INSERT INTO delegation_operations
		(request_id, operation_id, request_json, state, progress, session_id, chief_session_id, ticket_id, resolved_preferences,
		 base_commit, parent_seed_id, handover_seed_rev, handover_tender, created_at, updated_at, profile_id)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(request_id) DO NOTHING",
                    params![
                        request_id,
                        operation_id,
                        request_json,
                        ACCEPTED,
                        "accepted by daemon",
                        session_id.as_str(),
                        chief_session_id.as_str(),
                        seed_id,
                        resolved_preferences,
                        base_commit,
                        parent_seed_id,
                        handover.seed_rev,
                        tender,
                        stamp,
                        stamp,
                        claimed.profile_id
                    ],
                );
                let rows = match inserted {
                    Ok(rows) => rows,
                    Err(err)
                        if !seed_id.is_empty()
                            && err.to_string().contains("delegation_operations.ticket_id") =>
                    {
                        return Err(StoreError::of(
                            Kind::SeedDelegationReserved,
                            format!("seed already has a delegation being prepared: {seed_id}"),
                        ));
                    }
                    Err(err) => {
                        return Err(StoreError::from(err).context("claim delegation operation"));
                    }
                };
                let record = get_delegation_operation(home, &request_id)?;
                if record.request_json != request_json {
                    return Err(another_request());
                }
                Ok((record, rows == 1))
            })
            .await
    }

    /// The operation with this request id or operation id.
    pub(crate) async fn delegation_operation(&self, id: &str) -> Result<DelegationOperationRecord> {
        let id = id.to_string();
        self.0
            .read(move |files| get_delegation_operation(files.home(), &id))
            .await
    }

    /// The roles of the sessions that are open.
    pub async fn session_delegation_roles(
        &self,
    ) -> Result<HashMap<SessionID, SessionDelegationRole>> {
        self.delegation_roles_where("session.closed_at = ''", None)
            .await
    }

    pub async fn session_delegation_role(
        &self,
        id: &SessionID,
    ) -> Result<Option<SessionDelegationRole>> {
        let mut roles = self
            .delegation_roles_where("session.id = ?", Some(id.as_str().to_owned()))
            .await?;
        Ok(roles.remove(id))
    }

    async fn delegation_roles_where(
        &self,
        filter: &'static str,
        arg: Option<String>,
    ) -> Result<HashMap<SessionID, SessionDelegationRole>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT operation.session_id, operation.resolved_preferences
		FROM sessions AS session JOIN delegation_operations AS operation ON operation.session_id = session.id
		WHERE {filter} AND operation.resolved_preferences != ''
		ORDER BY operation.created_at, operation.request_id"
                );
                let found = files
                    .home()
                    .all(&query, rusqlite::params_from_iter(arg), |row| {
                        Ok((row.scalar::<SessionID>(0)?, row.get::<String>(1)?))
                    })
                    .doing(|| "read session delegation roles")?;
                let mut roles = HashMap::new();
                for (session, raw) in found {
                    let resolved = gojson::parse::<Option<Resolved>>(raw.as_bytes())
                        .doing(|| format!("decode delegation role for session {session}"))?
                        .unwrap_or_default();
                    roles.remove(&session);
                    let name = resolved.role_name.trim();
                    if !name.is_empty() {
                        let role = SessionDelegationRole {
                            name: name.to_string(),
                            builtin: resolved.builtin,
                            icon: Some(resolved.role_icon).filter(|icon| !icon.is_empty()),
                        };
                        roles.insert(session, role);
                    }
                }
                Ok(roles)
            })
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn record_delegation_resolution(
        &self,
        id: &str,
        seed_id: &str,
        directory: &str,
        branch: &str,
        base_commit: &str,
        handoff_note_id: &str,
        now: SystemTime,
        changes: &DelegationChanges,
    ) -> Result<()> {
        let (id, seed_id) = (id.to_string(), seed_id.to_string());
        let (directory, branch) = (directory.to_string(), branch.to_string());
        let (base_commit, handoff_note_id) = (base_commit.to_string(), handoff_note_id.to_string());
        let changes = changes.clone();
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE delegation_operations SET
		ticket_id = CASE WHEN ? = '' THEN ticket_id ELSE ? END,
		directory = CASE WHEN ? = '' THEN directory ELSE ? END,
		branch = CASE WHEN ? = '' THEN branch ELSE ? END,
		base_commit = CASE WHEN ? = '' THEN base_commit ELSE ? END,
		handoff_note_id = CASE WHEN ? = '' THEN handoff_note_id ELSE ? END,
		updated_at = ? WHERE request_id = ? OR operation_id = ?",
                    params![
                        seed_id,
                        seed_id,
                        directory,
                        directory,
                        branch,
                        branch,
                        base_commit,
                        base_commit,
                        handoff_note_id,
                        handoff_note_id,
                        golang::sortable(now),
                        id,
                        id
                    ],
                )?;
                changes.notify();
                Ok(())
            })
            .await
    }

    pub async fn mark_delegation_worktree_owned(
        &self,
        id: &str,
        path: &str,
        token: &str,
        now: SystemTime,
        changes: &DelegationChanges,
    ) -> Result<()> {
        let (id, path, token) = (id.to_string(), path.to_string(), token.to_string());
        let changes = changes.clone();
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE delegation_operations SET worktree_path = ?, worktree_owned = 1, worktree_token = ?, updated_at = ?
		WHERE request_id = ? OR operation_id = ?",
                    params![path, token, golang::sortable(now), id, id],
                )?;
                changes.notify();
                Ok(())
            })
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn update_delegation_operation(
        &self,
        id: &str,
        state: &str,
        progress: &str,
        profile_id: &str,
        seed_id: &str,
        worktree_path: &str,
        result: Option<DelegateResult>,
        operation_error: Option<&str>,
        now: SystemTime,
        changes: &DelegationChanges,
    ) -> Result<()> {
        let (id, state, progress) = (id.to_string(), state.to_string(), progress.to_string());
        let (profile_id, mut seed_id) = (profile_id.to_string(), seed_id.to_string());
        let worktree_path = worktree_path.to_string();
        let error = operation_error.map(str::to_string);
        let changes = changes.clone();
        self.0
            .locked(move |files| {
                let encoded = match &result {
                    Some(result) => golang::json(result).doing(|| "encode delegation result")?,
                    None => String::new(),
                };
                let failure_code = error.as_deref().map_or("", delegation_failure_code);
                let error = error.unwrap_or_default();
                let (mut directory, mut branch) = (String::new(), String::new());
                if let Some(result) = result {
                    if seed_id.is_empty() {
                        seed_id = result.seed_id;
                    }
                    directory = result.directory;
                    branch = result.branch.unwrap_or_default();
                }
                files.home().exec(
                    "UPDATE delegation_operations SET state = ?, progress = ?,
		profile_id = CASE WHEN ? = '' THEN profile_id ELSE ? END,
		ticket_id = CASE WHEN ? = '' THEN ticket_id ELSE ? END,
		directory = CASE WHEN ? = '' THEN directory ELSE ? END,
		branch = CASE WHEN ? = '' THEN branch ELSE ? END,
		worktree_path = CASE WHEN ? = '' THEN worktree_path ELSE ? END,
		result_json = ?, error = ?, failure_code = ?, updated_at = ? WHERE (request_id = ? OR operation_id = ?)
		AND (state IN ('accepted', 'preparing') OR ? NOT IN ('accepted', 'preparing'))",
                    params![
                        state,
                        progress,
                        profile_id,
                        profile_id,
                        seed_id,
                        seed_id,
                        directory,
                        directory,
                        branch,
                        branch,
                        worktree_path,
                        worktree_path,
                        encoded,
                        error,
                        failure_code,
                        golang::sortable(now),
                        id,
                        id,
                        state
                    ],
                )?;
                changes.notify();
                Ok(())
            })
            .await
    }

    /// Fails the operation, together with the job that tells of it. Whoever calls it wakes the queue.
    pub async fn fail_delegation_operation(
        &self,
        id: &str,
        error: &str,
        tell: NewJob,
        now: SystemTime,
        changes: &DelegationChanges,
    ) -> Result<()> {
        let (id, error, changes) = (id.to_string(), error.to_string(), changes.clone());
        let due = self.0.clock.now();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                tx.exec(
                    "UPDATE delegation_operations SET state = ?, progress = 'delegation failed', result_json = '', error = ?, failure_code = ?, updated_at = ?
		WHERE operation_id = ?",
                    params![
                        FAILED,
                        error,
                        delegation_failure_code(&error),
                        golang::sortable(now),
                        id
                    ],
                )?;
                enqueue_in(&tx, tell, due)?;
                tx.commit()?;
                changes.notify();
                Ok(())
            })
            .await
    }

    /// Fails the delegation that still reserves the session, if there is one.
    pub async fn fail_pending_delegation_of(
        &self,
        session: &str,
        error: &'static str,
        now: SystemTime,
        changes: &DelegationChanges,
    ) -> Result<bool> {
        let (session, changes) = (session.to_string(), changes.clone());
        self.0
            .locked(move |files| {
                let failed = files.home().exec(
                    "UPDATE delegation_operations SET state = ?, progress = 'delegation failed', error = ?, failure_code = ?, updated_at = ?
		WHERE session_id = ? AND state IN (?, ?)",
                    params![
                        FAILED,
                        error,
                        delegation_failure_code(error),
                        golang::sortable(now),
                        session,
                        ACCEPTED,
                        PREPARING
                    ],
                )?;
                changes.notify();
                Ok(failed > 0)
            })
            .await
    }

    /// What is accepted or being prepared, the oldest first.
    pub async fn pending_delegation_operations(&self) -> Result<Vec<DelegationOperationRecord>> {
        self.0
            .read(|files| {
                let home = files.home();
                let query = "SELECT request_id FROM delegation_operations WHERE state IN (?, ?) ORDER BY created_at";
                let ids: Vec<String> = home.column(query, [ACCEPTED, PREPARING])?;
                ids.iter()
                    .map(|id| get_delegation_operation(home, id))
                    .collect()
            })
            .await
    }

    pub async fn delegation_session_reserved(&self, session: &SessionID) -> bool {
        let query =
            "SELECT 1 FROM delegation_operations WHERE session_id = ? AND state IN (?, ?) LIMIT 1";
        self.operation_of_session(query, session, &[ACCEPTED, PREPARING])
            .await
    }

    pub async fn session_delegated(&self, session: &SessionID) -> bool {
        let query =
            "SELECT 1 FROM delegation_operations WHERE session_id = ? AND state != ? LIMIT 1";
        self.operation_of_session(query, session, &[FAILED]).await
    }

    async fn operation_of_session(
        &self,
        query: &'static str,
        session: &SessionID,
        states: &'static [&'static str],
    ) -> bool {
        let session = session.as_str().trim().to_string();
        if session.is_empty() {
            return false;
        }
        self.0
            .read(move |files| {
                let args = std::iter::once(session.as_str()).chain(states.iter().copied());
                let found = files
                    .home()
                    .one(query, rusqlite::params_from_iter(args), |_| Ok(()));
                Ok(found.optional()?.is_some())
            })
            .await
            .unwrap_or_default()
    }
}
