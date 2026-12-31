use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

use attn_asks::automation::{DefinitionSpec, ScheduleSpec, Snapshot, Target};
use attn_documents::bot;
use attn_machine::jobs::NewJob;
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::golang::text::to_lower;
use attn_rt::{gojson, golang};
use rusqlite::{Connection, OptionalExtension, Params, params};
use serde_json::Value;

use crate::automation_guards::{AutomationGuardCheck, record_automation_guard_launch};
use crate::automation_versions::{keep_unversioned_automation_spec, record_automation_version};
use crate::bus;
use crate::error::{Kind, Result, StoreError};
use crate::job_store::enqueue_in;
use crate::launch_desktops::{
    LaunchDesktopSetting, rename_ephemeral_launch_desktop, save_launch_setting,
    start_on_own_desktop,
};
use crate::profiles::load_live_profile;
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

pub const AUTOMATION_RUN_STATE_PENDING: &str = "pending";
pub const AUTOMATION_RUN_STATE_DELIVERED: &str = "delivered";
pub const AUTOMATION_RUN_STATE_FAILED: &str = "failed";
pub const AUTOMATION_RUN_STATE_CANCELLED: &str = "cancelled";

pub const AUTOMATION_CANCEL_REASON_REVIEW_WITHDRAWN: &str = "review_withdrawn";
pub const AUTOMATION_CANCEL_REASON_DEFINITION_DISABLED: &str = "definition_disabled";
pub const AUTOMATION_CANCEL_REASON_DEFINITION_DELETED: &str = "definition_deleted";
pub const AUTOMATION_CANCEL_REASON_HOME_MOVED: &str = "home_moved";
pub const AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY: &str = "routine_chat_busy";

pub const AUTOMATION_CANCEL_REASON_STOPPED: &str = "stopped";

pub const AUTOMATION_BINDING_STATUS_ACTIVE: &str = "active";
pub const AUTOMATION_BINDING_STATUS_RELEASED: &str = "released";

pub const AUTOMATION_BINDING_RELEASED_CONTRACT_ROTATED: &str = "contract_rotated";
pub const AUTOMATION_BINDING_RELEASED_TICKET_SWEPT: &str = "ticket_swept";
pub const AUTOMATION_BINDING_RELEASED_DEFINITION_DELETED: &str = "definition_deleted";
pub const AUTOMATION_BINDING_RELEASED_LAUNCH_FAILED: &str = "launch_failed";
pub const AUTOMATION_BINDING_RELEASED_UNRESUMABLE: &str = "unresumable";
pub const AUTOMATION_BINDING_RELEASED_OTHER_MACHINE: &str = "other_machine";

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationDefinition {
    pub id: i64,
    pub name: String,
    pub spec_json: String,
    pub profile_id: String,
    pub enabled: bool,
    pub revision: i64,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
    pub deleted_at: Option<SystemTime>,
    /// The Actor that saved it last, or empty for a definition from before attn kept that.
    pub changed_by: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationRun {
    pub id: String,
    pub occurrence_id: String,
    pub definition_id: i64,
    pub definition_revision: i64,
    pub snapshot_json: String,
    pub state: String,
    pub cancel_reason: String,
    pub attempts: i64,
    pub last_error: String,
    pub fix: Option<AutomationRunFix>,
    pub seed_id: String,
    pub session_id: SessionID,
    pub profile_id: String,
    pub resolved_location_json: String,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
    pub delivered_at: Option<SystemTime>,
    pub launched_at: Option<SystemTime>,
    pub outcome: String,
    pub line: String,
    pub ended_at: Option<SystemTime>,
    pub exit_code: Option<i64>,
}

/// How the command of a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationCommandEnd {
    pub state: &'static str,
    pub cancel_reason: &'static str,
    pub error: String,
    pub exit_code: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationRunFix {
    pub agent: String,
    pub directory: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationContinuityBinding {
    pub id: String,
    pub continuity_key: String,
    pub definition_id: i64,
    pub seed_id: String,
    pub origin_run_id: String,
    pub session_id: SessionID,
    pub profile_id: String,
    pub status: String,
    pub released_reason: String,
    pub released_at: Option<SystemTime>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationOccurrence {
    pub id: String,
    pub provider: String,
    pub occurrence_key: String,
    pub subject_key: String,
    pub payload_json: String,
    pub definition_id: i64,
    pub observed_at: SystemTime,
    pub created_at: SystemTime,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationProvenanceRecord {
    pub run_id: String,
    pub definition_name: String,
    pub definition_spec_json: String,
    pub singleton_session_id: SessionID,
    pub definition_id: i64,
    pub session_id: SessionID,
    pub seed_id: String,
    pub provider: String,
    pub subject_key: String,
    pub payload_json: String,
    pub created_at: SystemTime,
}

/// The ids that a claim uses for a new run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationRunReservation {
    pub run_id: String,
    pub occurrence_id: String,
    pub seed_id: String,
    pub session_id: SessionID,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationReviewRequestCandidate {
    pub subject_key: String,
    pub head_sha: String,
    pub cycle: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationReviewRequestObservation {
    pub subject_key: String,
    pub head_sha: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationRunWithOccurrenceKey {
    pub run: AutomationRun,
    pub occurrence_key: String,
    pub provenance: AutomationProvenanceRecord,
}

const AUTOMATION_SINGLETON_SESSION_COLUMN: &str = "COALESCE((
	SELECT session_id FROM automation_continuity_bindings
	WHERE definition_id=r.definition_id AND continuity_key='singleton' AND status='active'
), '')";

const AUTOMATION_DEFINITION_COLUMNS: &str =
    "id,name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at,changed_by";

const AUTOMATION_CONTINUITY_BINDING_COLUMNS: &str = "id,definition_id,continuity_key,seed_id,origin_run_id,session_id,profile_id,status,released_reason,released_at,created_at,updated_at";

pub(crate) const AUTOMATION_RUN_COLUMNS: &str = "id,definition_id,occurrence_id,definition_revision,snapshot_json,state,cancel_reason,attempts,last_error,seed_id,session_id,profile_id,resolved_location_json,created_at,updated_at,delivered_at,launched_at,fix_agent,fix_directory,outcome,line,ended_at,exit_code";

const AUTOMATION_RUN_COLUMNS_QUALIFIED: &str = "r.id,r.definition_id,r.occurrence_id,r.definition_revision,r.snapshot_json,r.state,r.cancel_reason,r.attempts,r.last_error,r.seed_id,r.session_id,r.profile_id,r.resolved_location_json,r.created_at,r.updated_at,r.delivered_at,r.launched_at,r.fix_agent,r.fix_directory,r.outcome,r.line,r.ended_at,r.exit_code";

/// The first column after those of a run.
const AFTER_RUN_COLUMNS: usize = 23;

pub(crate) fn stored_time(row: &Row, column: usize) -> rusqlite::Result<SystemTime> {
    let text: String = row.get(column)?;
    Ok(parse_store_time(&text).unwrap_or_else(golang::zero_time))
}

fn optional_time(row: &Row, column: usize) -> rusqlite::Result<Option<SystemTime>> {
    let text: String = row.get(column)?;
    let parsed = || parse_store_time(&text).unwrap_or_else(golang::zero_time);
    Ok((!text.is_empty()).then(parsed))
}

pub(crate) const RFC3339_NANO_LAYOUT: &str = "2006-01-02T15:04:05.999999999Z07:00";

/// Go's docstore.ParseTime, for a column that the store writes itself.
pub(crate) fn parse_time(text: &str) -> Result<SystemTime> {
    parse_time_as(text, "2006-01-02T15:04:05Z07:00")
}

/// Go's time.Parse, with its words for a text that does not start with a year.
pub(crate) fn parse_time_as(text: &str, layout: &str) -> Result<SystemTime> {
    golang::parse_rfc3339(text).ok_or_else(|| {
        let text = golang::quote(text);
        StoreError::new(format!(
            "parsing time {text} as \"{layout}\": cannot parse {text} as \"2006\""
        ))
    })
}

fn definition(row: &Row) -> rusqlite::Result<AutomationDefinition> {
    Ok(AutomationDefinition {
        id: row.get(0)?,
        name: row.get(1)?,
        enabled: row.get::<i64>(2)? != 0,
        revision: row.get(3)?,
        spec_json: row.get(4)?,
        profile_id: row.get(5)?,
        created_at: stored_time(row, 6)?,
        updated_at: stored_time(row, 7)?,
        deleted_at: optional_time(row, 8)?,
        changed_by: row.get(9)?,
    })
}

pub(crate) fn definitions_where(
    conn: &Connection,
    filter: &str,
    args: impl Params,
) -> rusqlite::Result<Vec<AutomationDefinition>> {
    let query = format!(
        "SELECT {AUTOMATION_DEFINITION_COLUMNS} FROM automation_definitions WHERE {filter}"
    );
    conn.all(&query, args, definition)
}

fn binding(row: &Row) -> rusqlite::Result<AutomationContinuityBinding> {
    Ok(AutomationContinuityBinding {
        id: row.get(0)?,
        definition_id: row.get(1)?,
        continuity_key: row.get(2)?,
        seed_id: row.get(3)?,
        origin_run_id: row.get(4)?,
        session_id: row.scalar(5)?,
        profile_id: row.get(6)?,
        status: row.get(7)?,
        released_reason: row.get(8)?,
        released_at: optional_time(row, 9)?,
        created_at: stored_time(row, 10)?,
        updated_at: stored_time(row, 11)?,
    })
}

pub(crate) fn run(row: &Row) -> rusqlite::Result<AutomationRun> {
    let (agent, directory): (String, String) = (row.get(17)?, row.get(18)?);
    Ok(AutomationRun {
        id: row.get(0)?,
        definition_id: row.get(1)?,
        occurrence_id: row.get(2)?,
        definition_revision: row.get(3)?,
        snapshot_json: row.get(4)?,
        state: row.get(5)?,
        cancel_reason: row.get(6)?,
        attempts: row.get(7)?,
        last_error: row.get(8)?,
        seed_id: row.get(9)?,
        session_id: row.scalar(10)?,
        profile_id: row.get(11)?,
        resolved_location_json: row.get(12)?,
        created_at: stored_time(row, 13)?,
        updated_at: stored_time(row, 14)?,
        delivered_at: optional_time(row, 15)?,
        launched_at: optional_time(row, 16)?,
        fix: (!agent.is_empty()).then_some(AutomationRunFix { agent, directory }),
        outcome: row.get(19)?,
        line: row.get(20)?,
        ended_at: optional_time(row, 21)?,
        exit_code: row.get(22)?,
    })
}

fn run_of(conn: &Connection, id: &str) -> Result<Option<AutomationRun>> {
    let query = format!("SELECT {AUTOMATION_RUN_COLUMNS} FROM automation_runs WHERE id=?");
    Ok(conn.one(&query, [id], run).optional()?)
}

fn run_with_occurrence_key(row: &Row) -> rusqlite::Result<AutomationRunWithOccurrenceKey> {
    let run = run(row)?;
    let provenance = AutomationProvenanceRecord {
        run_id: run.id.clone(),
        definition_id: run.definition_id,
        session_id: run.session_id.clone(),
        seed_id: run.seed_id.clone(),
        created_at: run.created_at,
        definition_name: row.get(AFTER_RUN_COLUMNS + 1)?,
        definition_spec_json: row.get(AFTER_RUN_COLUMNS + 2)?,
        provider: row.get(AFTER_RUN_COLUMNS + 3)?,
        subject_key: row.get(AFTER_RUN_COLUMNS + 4)?,
        payload_json: row.get(AFTER_RUN_COLUMNS + 5)?,
        singleton_session_id: row.scalar(AFTER_RUN_COLUMNS + 6)?,
    };
    Ok(AutomationRunWithOccurrenceKey {
        occurrence_key: row.get(AFTER_RUN_COLUMNS)?,
        provenance,
        run,
    })
}

fn provenance_query(filter: &str) -> String {
    format!(
        "SELECT r.id,r.definition_id,d.name,d.spec_json,r.session_id,r.seed_id,
			o.provider,o.subject_key,o.payload_json,r.created_at,{AUTOMATION_SINGLETON_SESSION_COLUMN}
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		{filter}"
    )
}

fn provenance(row: &Row) -> rusqlite::Result<AutomationProvenanceRecord> {
    Ok(AutomationProvenanceRecord {
        run_id: row.get(0)?,
        definition_id: row.get(1)?,
        definition_name: row.get(2)?,
        definition_spec_json: row.get(3)?,
        session_id: row.scalar(4)?,
        seed_id: row.get(5)?,
        provider: row.get(6)?,
        subject_key: row.get(7)?,
        payload_json: row.get(8)?,
        created_at: stored_time(row, 9)?,
        singleton_session_id: row.scalar(10)?,
    })
}

fn review_occurrence_prefix(subject_key: &str, cycle: i64) -> String {
    format!("review_requested:{subject_key}:{cycle}:")
}

fn review_head(head_sha: &str) -> String {
    to_lower(head_sha.trim())
}

fn review_payload_head(payload_json: &str) -> String {
    let payload = gojson::parse::<Value>(payload_json.as_bytes()).unwrap_or_default();
    review_head(payload["head_sha"].as_str().unwrap_or_default())
}

struct ReviewCycleStatus {
    has_occurrence: bool,
    has_pending: bool,
    matches_head: bool,
}

impl ReviewCycleStatus {
    fn needs_claim(&self) -> bool {
        self.has_pending || !self.has_occurrence || !self.matches_head
    }
}

fn review_cycle_status(
    conn: &Connection,
    definition_id: i64,
    subject_key: &str,
    cycle: i64,
    head_sha: &str,
) -> Result<ReviewCycleStatus> {
    let prefix = review_occurrence_prefix(subject_key, cycle);
    let head_sha = review_head(head_sha);
    let rows: Vec<(String, String)> = conn.all(
        "
		SELECT o.occurrence_key,r.state
		FROM automation_occurrences o
		JOIN automation_runs r ON r.occurrence_id=o.id
		WHERE o.definition_id=? AND o.provider='github' AND o.subject_key=?
		  AND instr(o.occurrence_key,?)=1
	",
        params![definition_id, subject_key, prefix],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let wanted = format!("{prefix}{head_sha}");
    Ok(ReviewCycleStatus {
        has_occurrence: !rows.is_empty(),
        has_pending: rows
            .iter()
            .any(|(_, state)| state == AUTOMATION_RUN_STATE_PENDING),
        matches_head: rows
            .iter()
            .any(|(key, _)| head_sha.is_empty() || *key == wanted),
    })
}

/// A one-time schedule is due however long ago its moment was.
fn schedule_start(schedule: Option<&ScheduleSpec>, now: SystemTime) -> SystemTime {
    match schedule.is_some_and(ScheduleSpec::one_time) {
        true => UNIX_EPOCH,
        false => now,
    }
}

fn set_schedule_cursor(conn: &Connection, definition_id: i64, at: SystemTime) -> Result<()> {
    conn.exec(
        "INSERT INTO automation_provider_cursors(definition_id,provider,scope,observed_at) VALUES(?,'schedule','*',?) ON CONFLICT(definition_id,provider,scope) DO UPDATE SET observed_at=excluded.observed_at",
        params![definition_id, golang::sortable(at)],
    )?;
    Ok(())
}

fn activate_review_requests(tx: &Connection, definition_id: i64, now: SystemTime) -> Result<()> {
    tx.exec(
        "UPDATE automation_review_request_edges SET active=0,updated_at=? WHERE definition_id=?",
        params![golang::rfc3339(now), definition_id],
    )?;
    tx.exec(
        "DELETE FROM automation_provider_cursors WHERE definition_id=? AND provider='github_review_requested' AND scope<>'*'",
        [definition_id],
    )?;
    fence_provider_cursors(tx, definition_id, now)
}

fn fence_provider_cursors(tx: &Connection, definition_id: i64, now: SystemTime) -> Result<()> {
    tx.exec(
        "INSERT INTO automation_provider_cursors(definition_id,provider,scope,observed_at) VALUES(?,'github_review_requested','*',?) ON CONFLICT(definition_id,provider,scope) DO UPDATE SET observed_at=excluded.observed_at",
        params![definition_id, golang::sortable(now)],
    )?;
    Ok(())
}

fn observation_before_fence(
    tx: &Connection,
    definition_id: i64,
    observed_at: &str,
) -> Result<bool> {
    Ok(tx.value(
        "SELECT EXISTS (
		SELECT 1 FROM automation_provider_cursors
		WHERE definition_id = ? AND provider = 'github_review_requested' AND scope = '*' AND observed_at > ?
	)",
        params![definition_id, observed_at],
    )?)
}

fn pending_run_in_thread(
    tx: &Connection,
    definition_id: i64,
    provider: &str,
    subject_key: &str,
) -> Result<bool> {
    Ok(tx.value(
        "
		SELECT EXISTS(
			SELECT 1
			FROM automation_runs r
			JOIN automation_occurrences o ON o.id=r.occurrence_id
			WHERE r.definition_id=? AND o.provider=? AND (?='' OR o.subject_key=?) AND r.state=?
		)
	",
        params![
            definition_id,
            provider,
            subject_key,
            subject_key,
            AUTOMATION_RUN_STATE_PENDING
        ],
    )?)
}

fn refuse_second_command_run(
    tx: &Connection,
    definition_id: i64,
    snapshot_json: &str,
) -> Result<()> {
    let runs_command = gojson::parse::<Snapshot>(snapshot_json.as_bytes())
        .is_ok_and(|snapshot| matches!(snapshot.target(), Target::Command(_)));
    if runs_command && has_pending_run(tx, definition_id)? {
        return Err(StoreError::of(
            Kind::AutomationCommandRuns,
            format!("the command of automation {definition_id} still runs"),
        ));
    }
    Ok(())
}

fn has_pending_run(conn: &Connection, definition_id: i64) -> Result<bool> {
    Ok(conn.value(
        "SELECT EXISTS (SELECT 1 FROM automation_runs WHERE definition_id=? AND state=?)",
        params![definition_id, AUTOMATION_RUN_STATE_PENDING],
    )?)
}

/// The seed and the session of the thread's active binding go into `ids`. A thread without one gets a binding to them, and
/// so does a thread that began under another contract, which keeps its seed.
fn join_continuity_binding(
    tx: &Connection,
    definition_id: i64,
    continuity_key: &str,
    profile_id: &str,
    snapshot_json: &str,
    ids: &mut AutomationRunReservation,
    now: SystemTime,
) -> Result<()> {
    let bound: Option<(String, SessionID, String)> = tx
        .one(
            "SELECT seed_id,session_id,origin_run_id FROM automation_continuity_bindings WHERE definition_id=? AND continuity_key=? AND status=?",
            params![definition_id, continuity_key, AUTOMATION_BINDING_STATUS_ACTIVE],
            |row| Ok((row.get(0)?, row.scalar(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((seed_id, session_id, origin_run_id)) = bound {
        if began_under_the_contract(tx, &origin_run_id, snapshot_json)? {
            ids.seed_id = seed_id;
            ids.session_id = session_id;
            return Ok(());
        }
        let why = AUTOMATION_BINDING_RELEASED_CONTRACT_ROTATED;
        release_continuity_binding(tx, definition_id, continuity_key, why, now)?;
    }
    let now = golang::rfc3339(now);
    let edited = seed_of_edited_thread(tx, definition_id, continuity_key)?;
    if !edited.is_empty() {
        ids.seed_id = edited;
    }
    tx.exec(
        "INSERT INTO automation_continuity_bindings(id,definition_id,continuity_key,seed_id,origin_run_id,ticket_id,session_id,profile_id,status,created_at,updated_at) VALUES(?,?,?,?,?,'',?,?,?,?,?)",
        params![
            uuid::Uuid::new_v4().to_string(),
            definition_id,
            continuity_key,
            ids.seed_id,
            ids.run_id,
            ids.session_id.as_str(),
            profile_id,
            AUTOMATION_BINDING_STATUS_ACTIVE,
            now,
            now
        ],
    )?;
    Ok(())
}

fn began_under_the_contract(
    tx: &Connection,
    origin_run_id: &str,
    snapshot_json: &str,
) -> Result<bool> {
    let query = "SELECT snapshot_json FROM automation_runs WHERE id=?";
    let origin: Option<String> = tx.value(query, [origin_run_id]).optional()?;
    let Some(origin) = origin else {
        return Ok(true);
    };
    let [origin, current] =
        [&origin[..], snapshot_json].map(|snapshot| gojson::parse::<Snapshot>(snapshot.as_bytes()));
    Ok(origin?.continuation_contract() == current?.continuation_contract())
}

fn release_continuity_binding(
    conn: &Connection,
    definition_id: i64,
    continuity_key: &str,
    reason: &str,
    now: SystemTime,
) -> Result<()> {
    let now = golang::rfc3339(now);
    conn.exec(
        "UPDATE automation_continuity_bindings SET status=?,released_reason=?,released_at=?,updated_at=? WHERE definition_id=? AND continuity_key=? AND status=?",
        params![AUTOMATION_BINDING_STATUS_RELEASED, reason, now, now, definition_id, continuity_key, AUTOMATION_BINDING_STATUS_ACTIVE],
    )?;
    Ok(())
}

fn seed_of_edited_thread(
    tx: &Connection,
    definition_id: i64,
    continuity_key: &str,
) -> Result<String> {
    let last: Option<(String, String)> = tx
        .one(
            "SELECT seed_id,released_reason FROM automation_continuity_bindings WHERE definition_id=? AND continuity_key=? ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![definition_id, continuity_key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(last
        .filter(|(_, reason)| reason == AUTOMATION_BINDING_RELEASED_CONTRACT_ROTATED)
        .map(|(seed_id, _)| seed_id)
        .unwrap_or_default())
}

struct Claimable {
    revision: i64,
    enabled: bool,
    profile_id: String,
}

fn claimable(tx: &Connection, definition_id: i64) -> Result<Claimable> {
    Ok(tx.one(
        "SELECT revision,enabled,profile_id FROM automation_definitions WHERE id=? AND deleted_at=''",
        [definition_id],
        |row| {
            Ok(Claimable {
                revision: row.get(0)?,
                enabled: row.get::<i64>(1)? != 0,
                profile_id: row.get(2)?,
            })
        },
    )?)
}

/// The definition as it has to be for a claim: at the revision that was seen, and enabled.
fn claimable_at(
    tx: &Connection,
    definition_id: i64,
    expected_revision: i64,
    changed: &str,
) -> Result<Claimable> {
    let found = claimable(tx, definition_id)?;
    if found.revision != expected_revision {
        return Err(StoreError::new(changed));
    }
    if !found.enabled {
        return Err(StoreError::new(format!(
            "automation {definition_id} is disabled"
        )));
    }
    Ok(found)
}

const DEFINITION_CHANGED: &str = "automation definition changed while accepting observation";

struct NewRun<'a> {
    definition_id: i64,
    provider: &'a str,
    occurrence_key: &'a str,
    subject_key: &'a str,
    payload_json: &'a str,
    snapshot_json: &'a str,
    observed_at: SystemTime,
    claimed: &'a Claimable,
}

impl NewRun<'_> {
    fn insert(&self, tx: &Connection, ids: &AutomationRunReservation) -> Result<()> {
        let now = golang::rfc3339(self.observed_at);
        tx.exec(
            &format!(
                "INSERT INTO automation_occurrences(id,definition_id,provider,occurrence_key,subject_key,observed_at,payload_json,created_at) VALUES(?,?, '{}',?,?,?,?,?)",
                self.provider
            ),
            params![
                ids.occurrence_id,
                self.definition_id,
                self.occurrence_key,
                self.subject_key,
                now,
                self.payload_json,
                now
            ],
        )?;
        tx.exec(
            "INSERT INTO automation_runs(id,definition_id,occurrence_id,definition_revision,snapshot_json,state,seed_id,ticket_id,session_id,profile_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?,'',?,?,?,?)",
            params![
                ids.run_id,
                self.definition_id,
                ids.occurrence_id,
                self.claimed.revision,
                self.snapshot_json,
                AUTOMATION_RUN_STATE_PENDING,
                ids.seed_id,
                ids.session_id.as_str(),
                self.claimed.profile_id,
                now,
                now
            ],
        )?;
        Ok(())
    }
}

/// The run that an occurrence of `provider` with this key already has.
fn run_of_occurrence(
    conn: &Connection,
    definition_id: i64,
    provider: &str,
    occurrence_key: &str,
) -> Result<Option<String>> {
    let query = format!(
        "SELECT r.id FROM automation_occurrences o JOIN automation_runs r ON r.occurrence_id=o.id WHERE o.definition_id=? AND o.provider='{provider}' AND o.occurrence_key=?"
    );
    let found = conn.value(&query, params![definition_id, occurrence_key]);
    Ok(found.optional()?)
}

impl Store {
    pub async fn automation_review_request_head_needs_claim(
        &self,
        definition_id: i64,
        subject_key: &str,
        cycle: i64,
        head_sha: &str,
    ) -> Result<bool> {
        let (subject_key, head_sha) = (subject_key.to_string(), head_sha.to_string());
        self.0
            .read(move |files| {
                let edge: Option<(i64, i64, i64)> = files
                    .home()
                    .one(
                        "SELECT active,cycle,baseline_cycle FROM automation_review_request_edges WHERE definition_id=? AND subject_key=?",
                        params![definition_id, subject_key],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                let Some((active, current_cycle, baseline_cycle)) = edge else {
                    return Ok(false);
                };
                if active != 1 || current_cycle != cycle || cycle <= baseline_cycle {
                    return Ok(false);
                }
                let status = review_cycle_status(
                    files.home(),
                    definition_id,
                    &subject_key,
                    cycle,
                    &head_sha,
                )?;
                Ok(status.needs_claim())
            })
            .await
    }

    /// An `id` of 0 makes a new definition. An empty `changed_fact` appends no
    /// event.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub(crate) async fn upsert_automation_definition_with_launch(
        &self,
        id: i64,
        name: &str,
        spec_json: &str,
        profile_id: &str,
        now: SystemTime,
        launch: Option<LaunchDesktopSetting>,
        restore: bool,
        changed_by: &str,
        changed_fact: &str,
    ) -> Result<AutomationDefinition> {
        let [name, spec_json, profile_id, changed_by, changed_fact] =
            [name, spec_json, profile_id, changed_by, changed_fact].map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let activation = id == 0;
                let (mut id, mut revision, mut enabled) = (id, 1_i64, true);
                let (mut old_spec, mut deleted_at) = (String::new(), String::new());
                let stored_now = golang::rfc3339(now);
                if activation {
                    load_live_profile(&tx, &profile_id)?;
                    tx.exec(
                        "INSERT INTO automation_definitions(name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at) VALUES(?,1,1,?,?,?,?,'')",
                        params![name, spec_json, profile_id, stored_now, stored_now],
                    )?;
                    id = tx.last_insert_rowid();
                } else {
                    let found: Option<(i64, String, bool, String)> = tx
                        .one(
                            "SELECT revision, spec_json, enabled, deleted_at FROM automation_definitions WHERE id=?",
                            [id],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                        )
                        .optional()?;
                    match found {
                        Some(found) if found.3.is_empty() || restore => {
                            (revision, old_spec, enabled, deleted_at) = found;
                        }
                        _ => {
                            return Err(StoreError::new(format!(
                                "automation {id} does not exist or was deleted; create a new automation without an id"
                            )));
                        }
                    }
                }
                let restored = !deleted_at.is_empty();
                let changed = activation || restored || old_spec != spec_json;
                if changed && !activation {
                    keep_unversioned_automation_spec(&tx, id)?;
                    revision += 1;
                }
                let mut spec: DefinitionSpec = gojson::parse(spec_json.as_bytes())?;
                spec.id = id;
                let canonical = golang::json(&spec)?;
                tx.exec(
                    "UPDATE automation_definitions SET name=?,enabled=?,revision=?,spec_json=?,updated_at=?,deleted_at='' WHERE id=?",
                    params![name, enabled, revision, canonical, stored_now, id],
                )?;
                if changed {
                    tx.exec(
                        "UPDATE automation_definitions SET changed_by=? WHERE id=?",
                        params![changed_by, id],
                    )?;
                    record_automation_version(&tx, id, now)?;
                }
                let previous: DefinitionSpec = match activation {
                    true => DefinitionSpec::default(),
                    false => gojson::parse(old_spec.as_bytes()).unwrap_or_default(),
                };
                let (schedule, before) = (&spec.trigger.schedule, &previous.trigger.schedule);
                if schedule.is_some() && (restored || before != schedule) {
                    set_schedule_cursor(&tx, id, schedule_start(schedule.as_ref(), now))?;
                }
                let item = id.to_string();
                const KIND: &str = "automation";
                if !spec.starts_agent() {
                    tx.exec(
                        "DELETE FROM launch_desktops WHERE kind = 'automation' AND item_id = ?",
                        [&item],
                    )?;
                } else if let Some(setting) = launch {
                    let bump_revision = !activation && old_spec == spec_json;
                    let at = golang::sortable(now);
                    save_launch_setting(&tx, &at, KIND, &item, &setting, bump_revision)?;
                } else if activation || restored || !previous.starts_agent() {
                    start_on_own_desktop(&tx, KIND, &item)?;
                }
                if !activation && spec.starts_agent() {
                    rename_ephemeral_launch_desktop(&tx, KIND, &item, &name)?;
                }
                if enabled && (activation || restored) {
                    activate_review_requests(&tx, id, now)?;
                } else if enabled {
                    fence_provider_cursors(&tx, id, now)?;
                }
                let query = format!(
                    "SELECT {AUTOMATION_DEFINITION_COLUMNS} FROM automation_definitions WHERE id=?"
                );
                let written = tx.one(&query, [id], definition)?;
                if !changed_fact.is_empty() {
                    bus::append(&tx, &[Event::new(&changed_fact, &item)], now)?;
                }
                tx.commit()?;
                Ok(written)
            })
            .await
    }

    /// The definition, and whether it changed. None when no live definition has the id. A definition that was as asked
    /// appends none of the facts.
    pub(crate) async fn set_automation_enabled(
        &self,
        id: i64,
        enabled: bool,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<(Option<AutomationDefinition>, bool)> {
        let set = move |files: &mut crate::Files| {
            let tx = files.begin()?;
            let found: Option<(i64, String)> = tx
                .one(
                    "SELECT enabled, spec_json FROM automation_definitions WHERE id=? AND deleted_at=''",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((old_enabled, spec_json)) = found else {
                return Ok(None);
            };
            if (old_enabled != 0) == enabled {
                return Ok(Some(false));
            }
            tx.exec(
                "UPDATE automation_definitions SET enabled=?, updated_at=? WHERE id=?",
                params![enabled, golang::rfc3339(now), id],
            )?;
            if enabled {
                activate_review_requests(&tx, id, now)?;
                let spec: DefinitionSpec = gojson::parse(spec_json.as_bytes())?;
                let start = schedule_start(spec.trigger.schedule.as_ref(), now);
                tx.exec(
                    "UPDATE automation_provider_cursors SET observed_at=? WHERE definition_id=? AND provider='schedule'",
                    params![golang::sortable(start), id],
                )?;
            }
            bus::append(&tx, &facts, now)?;
            tx.commit()?;
            Ok(Some(true))
        };
        match self.0.locked(set).await? {
            None => Ok((None, false)),
            Some(changed) => Ok((self.automation_definition(id).await?, changed)),
        }
    }

    pub(crate) async fn automation_definition(
        &self,
        id: i64,
    ) -> Result<Option<AutomationDefinition>> {
        self.definition_where("id=? AND deleted_at=''", id).await
    }

    pub(crate) async fn automation_definition_including_deleted(
        &self,
        id: i64,
    ) -> Result<Option<AutomationDefinition>> {
        self.definition_where("id=?", id).await
    }

    async fn definition_where(
        &self,
        filter: &'static str,
        id: i64,
    ) -> Result<Option<AutomationDefinition>> {
        self.0
            .read(move |files| Ok(definitions_where(files.home(), filter, [id])?.pop()))
            .await
    }

    pub async fn active_automation_continuity_binding(
        &self,
        definition_id: i64,
        continuity_key: &str,
    ) -> Result<Option<AutomationContinuityBinding>> {
        let continuity_key = continuity_key.to_string();
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {AUTOMATION_CONTINUITY_BINDING_COLUMNS} FROM automation_continuity_bindings WHERE definition_id=? AND continuity_key=? AND status=?"
                );
                let args = params![definition_id, continuity_key, AUTOMATION_BINDING_STATUS_ACTIVE];
                Ok(files.home().one(&query, args, binding).optional()?)
            })
            .await
    }

    /// Empty when no run started a binding of the seed.
    pub async fn origin_automation_run_id_for_seed(
        &self,
        definition_id: i64,
        seed_id: &str,
    ) -> Result<String> {
        let seed_id = seed_id.to_string();
        self.0
            .read(move |files| {
                let origin: Option<String> = files
                    .home()
                    .value(
                        "SELECT origin_run_id FROM automation_continuity_bindings WHERE definition_id=? AND seed_id=? AND origin_run_id<>'' ORDER BY created_at ASC, id ASC LIMIT 1",
                        params![definition_id, seed_id],
                    )
                    .optional()?;
                Ok(origin.unwrap_or_default())
            })
            .await
    }

    pub async fn release_automation_continuity_binding(
        &self,
        definition_id: i64,
        continuity_key: &str,
        reason: &str,
        now: SystemTime,
    ) -> Result<()> {
        let (continuity_key, reason) = (continuity_key.to_string(), reason.to_string());
        self.0
            .locked(move |files| {
                release_continuity_binding(
                    files.home(),
                    definition_id,
                    &continuity_key,
                    &reason,
                    now,
                )
            })
            .await
    }

    pub async fn release_automation_continuity_bindings(
        &self,
        definition_id: i64,
        reason: &str,
        now: SystemTime,
    ) -> Result<()> {
        let reason = reason.to_string();
        self.0
            .locked(move |files| {
                let now = golang::rfc3339(now);
                files.home().exec(
                    "UPDATE automation_continuity_bindings SET status=?,released_reason=?,released_at=?,updated_at=? WHERE definition_id=? AND status=?",
                    params![AUTOMATION_BINDING_STATUS_RELEASED, reason, now, now, definition_id, AUTOMATION_BINDING_STATUS_ACTIVE],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn automation_session_awaits_rotated_seed(
        &self,
        definition_id: i64,
        seed_id: &str,
        session: &SessionID,
        previous: &SessionID,
    ) -> Result<bool> {
        let [seed_id, session, previous] =
            [seed_id, session.as_str(), previous.as_str()].map(str::to_string);
        self.0
            .read(move |files| {
                Ok(files.home().value(
                    "
		SELECT EXISTS(
			SELECT 1 FROM automation_continuity_bindings
			WHERE definition_id=? AND seed_id=? AND session_id=? AND status=?
		) AND EXISTS(
			SELECT 1 FROM automation_continuity_bindings
			WHERE definition_id=? AND seed_id=? AND session_id=? AND released_reason=?
		) AND NOT EXISTS(
			SELECT 1 FROM automation_runs
			WHERE definition_id=? AND seed_id=? AND session_id=? AND state=?
		)
	",
                    params![
                        definition_id,
                        seed_id,
                        session,
                        AUTOMATION_BINDING_STATUS_ACTIVE,
                        definition_id,
                        seed_id,
                        previous,
                        AUTOMATION_BINDING_RELEASED_CONTRACT_ROTATED,
                        definition_id,
                        seed_id,
                        session,
                        AUTOMATION_RUN_STATE_DELIVERED
                    ],
                )?)
            })
            .await
    }

    pub async fn automation_session_has_continuity_binding(
        &self,
        session_id: &SessionID,
    ) -> Result<bool> {
        let session_id = session_id.to_string();
        self.0
            .read(move |files| {
                if session_id.is_empty() {
                    return Ok(false);
                }
                Ok(files.home().value(
                    "SELECT EXISTS(SELECT 1 FROM automation_continuity_bindings WHERE session_id=? AND status=?)",
                    params![session_id, AUTOMATION_BINDING_STATUS_ACTIVE],
                )?)
            })
            .await
    }

    pub async fn deactivate_automation_review_request_edges(
        &self,
        definition_id: i64,
        now: SystemTime,
    ) -> Result<()> {
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE automation_review_request_edges SET active=0,updated_at=? WHERE definition_id=?",
                    params![golang::rfc3339(now), definition_id],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn fence_automation_provider_cursors(
        &self,
        definition_id: i64,
        now: SystemTime,
    ) -> Result<()> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                fence_provider_cursors(&tx, definition_id, now)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    pub async fn delete_automation_definition(
        &self,
        id: i64,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                keep_unversioned_automation_spec(&tx, id)?;
                let stored_now = golang::rfc3339(now);
                let affected = tx.exec(
                    "UPDATE automation_definitions SET deleted_at=?, updated_at=?, revision=revision+1 WHERE id=? AND deleted_at=''",
                    params![stored_now, stored_now, id],
                )?;
                if affected == 0 {
                    return Err(StoreError::new(format!(
                        "automation {id} not found or already deleted"
                    )));
                }
                record_automation_version(&tx, id, now)?;
                bus::append(&tx, &facts, now)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// The live definitions of every profile.
    pub(crate) async fn automation_definitions(&self) -> Result<Vec<AutomationDefinition>> {
        self.0
            .read(|files| {
                Ok(definitions_where(
                    files.home(),
                    "deleted_at='' ORDER BY id",
                    [],
                )?)
            })
            .await
    }

    /// The ids of every profile's definitions.
    pub async fn automation_definition_ids_including_deleted(&self) -> Result<Vec<i64>> {
        let query = "SELECT id FROM automation_definitions ORDER BY id";
        self.0
            .read(move |files| Ok(files.home().column(query, [])?))
            .await
    }

    /// The run of this request, and whether this call made it.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn claim_manual_automation_run(
        &self,
        definition_id: i64,
        request_id: &str,
        subject_key: &str,
        payload_json: &str,
        expected_revision: i64,
        snapshot_json: &str,
        observed_at: SystemTime,
        ids: AutomationRunReservation,
    ) -> Result<(Option<AutomationRun>, bool)> {
        let key = format!("manual:{request_id}");
        let [subject_key, payload_json, snapshot_json] =
            [subject_key, payload_json, snapshot_json].map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                if let Some(existing) = run_of_occurrence(&tx, definition_id, "manual", &key)? {
                    drop(tx);
                    return Ok((run_of(files.home(), &existing)?, false));
                }
                let claimed = claimable_at(
                    &tx,
                    definition_id,
                    expected_revision,
                    "automation definition changed while starting run",
                )?;
                refuse_second_command_run(&tx, definition_id, &snapshot_json)?;
                NewRun {
                    definition_id,
                    provider: "manual",
                    occurrence_key: &key,
                    subject_key: &subject_key,
                    payload_json: &payload_json,
                    snapshot_json: &snapshot_json,
                    observed_at,
                    claimed: &claimed,
                }
                .insert(&tx, &ids)?;
                tx.commit()?;
                Ok((run_of(files.home(), &ids.run_id)?, true))
            })
            .await
    }

    /// The run of this occurrence, and whether this call made it. An empty `continuity_key` binds no thread.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn claim_scheduled_automation_run(
        &self,
        definition_id: i64,
        occurrence_key: &str,
        continuity_key: &str,
        expected_revision: i64,
        payload_json: &str,
        snapshot_json: &str,
        observed_at: SystemTime,
        reservation: AutomationRunReservation,
        guard_check: Option<AutomationGuardCheck>,
        facts: Vec<Event>,
    ) -> Result<(Option<AutomationRun>, bool)> {
        let [occurrence_key, continuity_key, payload_json, snapshot_json] =
            [occurrence_key, continuity_key, payload_json, snapshot_json].map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let existing = run_of_occurrence(&tx, definition_id, "schedule", &occurrence_key)?;
                if let Some(existing) = existing {
                    files.append_home_facts(&facts)?;
                    tx.commit()?;
                    return Ok((run_of(files.home(), &existing)?, false));
                }
                let claimed =
                    claimable_at(&tx, definition_id, expected_revision, DEFINITION_CHANGED)?;
                refuse_second_command_run(&tx, definition_id, &snapshot_json)?;
                let mut ids = reservation;
                if !continuity_key.is_empty() {
                    if pending_run_in_thread(&tx, definition_id, "schedule", "")? {
                        return Err(StoreError::new(
                            "an earlier scheduled automation run for this definition is still pending",
                        ));
                    }
                    join_continuity_binding(
                        &tx,
                        definition_id,
                        &continuity_key,
                        &claimed.profile_id,
                        &snapshot_json,
                        &mut ids,
                        observed_at,
                    )?;
                }
                NewRun {
                    definition_id,
                    provider: "schedule",
                    occurrence_key: &occurrence_key,
                    subject_key: &continuity_key,
                    payload_json: &payload_json,
                    snapshot_json: &snapshot_json,
                    observed_at,
                    claimed: &claimed,
                }
                .insert(&tx, &ids)?;
                record_automation_guard_launch(
                    &tx,
                    definition_id,
                    guard_check.as_ref(),
                    &ids.run_id,
                    observed_at,
                )?;
                files.append_home_facts(&facts)?;
                tx.commit()?;
                Ok((run_of(files.home(), &ids.run_id)?, true))
            })
            .await
    }

    pub(crate) async fn automation_schedule_cursor(
        &self,
        definition_id: i64,
    ) -> Result<Option<SystemTime>> {
        self.0
            .read(move |files| {
                let raw: Option<String> = files
                    .home()
                    .value(
                        "SELECT observed_at FROM automation_provider_cursors WHERE definition_id=? AND provider='schedule' AND scope='*'",
                        [definition_id],
                    )
                    .optional()?;
                raw.map(|raw| {
                    parse_time(&raw)
                        .map_err(|err| err.context("parse automation schedule cursor"))
                })
                .transpose()
            })
            .await
    }

    pub async fn set_automation_schedule_cursor(
        &self,
        definition_id: i64,
        at: SystemTime,
    ) -> Result<()> {
        self.0
            .locked(move |files| set_schedule_cursor(files.home(), definition_id, at))
            .await
    }

    /// Records which pull requests ask for a review on `host`, and answers with those that need a run.
    pub async fn reconcile_automation_review_request_heads(
        &self,
        definition_id: i64,
        host: &str,
        observations: Vec<AutomationReviewRequestObservation>,
        observed_at: SystemTime,
    ) -> Result<Vec<AutomationReviewRequestCandidate>> {
        let host = host.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let observed = golang::sortable(observed_at);
                let updated = golang::rfc3339(observed_at);
                if observation_before_fence(&tx, definition_id, &observed)? {
                    return Ok(Vec::new());
                }
                let cursor: Option<String> = tx
                    .value(
                        "SELECT observed_at FROM automation_provider_cursors WHERE definition_id=? AND provider='github_review_requested' AND scope=?",
                        params![definition_id, host],
                    )
                    .optional()?;
                let baselining = cursor.is_none();
                let cursor = cursor.and_then(|raw| golang::parse_rfc3339(&raw));
                if cursor.is_some_and(|cursor| observed_at < cursor) {
                    return Ok(Vec::new());
                }
                let mut current = HashMap::with_capacity(observations.len());
                for observation in observations {
                    let subject_key = observation.subject_key;
                    if subject_key.is_empty() || current.contains_key(&subject_key) {
                        continue;
                    }
                    current.insert(subject_key.clone(), review_head(&observation.head_sha));
                    let edge: Option<(i64, i64)> = tx
                        .one(
                            "SELECT active,cycle FROM automation_review_request_edges WHERE definition_id=? AND subject_key=?",
                            params![definition_id, subject_key],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()?;
                    match edge {
                        None => tx.exec(
                            "INSERT INTO automation_review_request_edges(definition_id,subject_key,host,active,cycle,last_observed_at,updated_at) VALUES(?,?,?,1,1,?,?)",
                            params![definition_id, subject_key, host, observed, updated],
                        )?,
                        Some((active, cycle)) => tx.exec(
                            "UPDATE automation_review_request_edges SET host=?,active=1,cycle=?,last_observed_at=?,updated_at=? WHERE definition_id=? AND subject_key=?",
                            params![host, cycle + i64::from(active == 0), observed, updated, definition_id, subject_key],
                        )?,
                    };
                }
                let active: Vec<String> = tx.column(
                    "SELECT subject_key FROM automation_review_request_edges WHERE definition_id=? AND host=? AND active=1",
                    params![definition_id, host],
                )?;
                for subject_key in active.iter().filter(|key| !current.contains_key(*key)) {
                    tx.exec(
                        "UPDATE automation_review_request_edges SET active=0,updated_at=? WHERE definition_id=? AND subject_key=?",
                        params![updated, definition_id, subject_key],
                    )?;
                }
                if baselining {
                    tx.exec(
                        "UPDATE automation_review_request_edges SET baseline_cycle=cycle WHERE definition_id=? AND host=? AND active=1",
                        params![definition_id, host],
                    )?;
                }
                let edges: Vec<(String, i64, i64)> = tx.all(
                    "SELECT subject_key,cycle,baseline_cycle FROM automation_review_request_edges WHERE definition_id=? AND host=? AND active=1 ORDER BY subject_key",
                    params![definition_id, host],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
                let mut candidates = Vec::new();
                for (subject_key, cycle, baseline) in edges {
                    if cycle <= baseline {
                        continue;
                    }
                    let head_sha = current.get(&subject_key).cloned().unwrap_or_default();
                    let status = review_cycle_status(
                        &tx,
                        definition_id,
                        &subject_key,
                        cycle,
                        &head_sha,
                    )?;
                    if status.needs_claim() {
                        candidates.push(AutomationReviewRequestCandidate {
                            subject_key,
                            head_sha,
                            cycle,
                        });
                    }
                }
                tx.exec(
                    "INSERT INTO automation_provider_cursors(definition_id,provider,scope,observed_at) VALUES(?,'github_review_requested',?,?) ON CONFLICT(definition_id,provider,scope) DO UPDATE SET observed_at=excluded.observed_at",
                    params![definition_id, host, observed],
                )?;
                tx.commit()?;
                Ok(candidates)
            })
            .await
    }

    pub async fn withdrawn_github_review_undelivered_runs(
        &self,
        definition_id: i64,
        host: &str,
    ) -> Result<Vec<AutomationRun>> {
        let host = host.to_string();
        self.0
            .read(move |files| {
                let query = format!(
                    "
		SELECT {AUTOMATION_RUN_COLUMNS_QUALIFIED}
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_review_request_edges e
		  ON e.definition_id=r.definition_id AND e.subject_key=o.subject_key
		WHERE r.definition_id=? AND e.host=? AND e.active=0
		  AND (r.state=? OR (r.state=? AND r.cancel_reason=?))
		  AND o.provider='github'
		  AND instr(o.occurrence_key,('review_requested:' || e.subject_key || ':' || CAST(e.cycle AS TEXT) || ':'))=1
		ORDER BY r.created_at
	"
                );
                let args = params![
                    definition_id,
                    host,
                    AUTOMATION_RUN_STATE_PENDING,
                    AUTOMATION_RUN_STATE_CANCELLED,
                    AUTOMATION_CANCEL_REASON_REVIEW_WITHDRAWN
                ];
                Ok(files.home().all(&query, args, run)?)
            })
            .await
    }

    /// The run of this review cycle, and whether this call made it. None, without an error, for an observation from
    /// before the definition's last fence.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn claim_github_review_automation_run(
        &self,
        definition_id: i64,
        subject_key: &str,
        cycle: i64,
        expected_revision: i64,
        payload_json: &str,
        snapshot_json: &str,
        observed_at: SystemTime,
        reserved: AutomationRunReservation,
        facts: Vec<Event>,
    ) -> Result<(Option<AutomationRun>, bool)> {
        let [subject_key, payload_json, snapshot_json] =
            [subject_key, payload_json, snapshot_json].map(str::to_string);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let observed = golang::sortable(observed_at);
                if observation_before_fence(&tx, definition_id, &observed)? {
                    return Ok((None, false));
                }
                let (active, current_cycle, baseline_cycle): (i64, i64, i64) = tx.one(
                    "SELECT active,cycle,baseline_cycle FROM automation_review_request_edges WHERE definition_id=? AND subject_key=?",
                    params![definition_id, subject_key],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
                if active == 0 || current_cycle != cycle || cycle <= baseline_cycle {
                    return Err(StoreError::new(
                        "review-request edge changed before occurrence claim",
                    ));
                }
                let head_sha = review_payload_head(&payload_json);
                if head_sha.is_empty() {
                    return Err(StoreError::new(format!(
                        "review occurrence payload for {subject_key} has no head_sha"
                    )));
                }
                let prefix = review_occurrence_prefix(&subject_key, cycle);
                let occurrence_key = format!("{prefix}{head_sha}");
                let pending: Option<String> = tx
                    .value(
                        "
		SELECT r.id
		FROM automation_occurrences o
		JOIN automation_runs r ON r.occurrence_id=o.id
		WHERE o.definition_id=? AND o.provider='github' AND o.subject_key=? AND r.state=?
		  AND instr(o.occurrence_key,?)=1
		ORDER BY r.created_at
		LIMIT 1
	",
                        params![definition_id, subject_key, AUTOMATION_RUN_STATE_PENDING, prefix],
                    )
                    .optional()?;
                let existing = match pending {
                    Some(pending) => Some(pending),
                    None => run_of_occurrence(&tx, definition_id, "github", &occurrence_key)?,
                };
                if let Some(existing) = existing {
                    files.append_home_facts(&facts)?;
                    tx.commit()?;
                    return Ok((run_of(files.home(), &existing)?, false));
                }
                let claimed =
                    claimable_at(&tx, definition_id, expected_revision, DEFINITION_CHANGED)?;
                if pending_run_in_thread(&tx, definition_id, "github", &subject_key)? {
                    return Err(StoreError::new(
                        "an earlier automation run for this subject is still pending",
                    ));
                }
                let mut ids = reserved;
                join_continuity_binding(
                    &tx,
                    definition_id,
                    &subject_key,
                    &claimed.profile_id,
                    &snapshot_json,
                    &mut ids,
                    observed_at,
                )?;
                NewRun {
                    definition_id,
                    provider: "github",
                    occurrence_key: &occurrence_key,
                    subject_key: &subject_key,
                    payload_json: &payload_json,
                    snapshot_json: &snapshot_json,
                    observed_at,
                    claimed: &claimed,
                }
                .insert(&tx, &ids)?;
                files.append_home_facts(&facts)?;
                tx.commit()?;
                Ok((run_of(files.home(), &ids.run_id)?, true))
            })
            .await
    }

    pub(crate) async fn automation_run(&self, id: &str) -> Result<Option<AutomationRun>> {
        let id = id.to_string();
        self.0.read(move |files| run_of(files.home(), &id)).await
    }

    pub async fn manual_automation_run(
        &self,
        definition_id: i64,
        request_id: &str,
    ) -> Result<Option<AutomationRun>> {
        let key = format!("manual:{request_id}");
        self.0
            .read(move |files| {
                match run_of_occurrence(files.home(), definition_id, "manual", &key)? {
                    Some(id) => run_of(files.home(), &id),
                    None => Ok(None),
                }
            })
            .await
    }

    pub(crate) async fn automation_runs_with_occurrence_keys(
        &self,
        definition_id: i64,
        limit: i64,
    ) -> Result<Vec<AutomationRunWithOccurrenceKey>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "
		SELECT {AUTOMATION_RUN_COLUMNS_QUALIFIED},o.occurrence_key,
			d.name,d.spec_json,o.provider,o.subject_key,o.payload_json,{AUTOMATION_SINGLETON_SESSION_COLUMN}
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		WHERE r.definition_id=?
		ORDER BY r.created_at DESC
		LIMIT ?
	"
                );
                let args = [definition_id, limit];
                Ok(files.home().all(&query, args, run_with_occurrence_key)?)
            })
            .await
    }

    /// By definition, for every profile's definitions.
    pub async fn latest_automation_run_per_definition(
        &self,
    ) -> Result<BTreeMap<i64, AutomationRunWithOccurrenceKey>> {
        self.0
            .read(|files| {
                let query = format!(
                    "
		SELECT {AUTOMATION_RUN_COLUMNS_QUALIFIED},o.occurrence_key,
			d.name,d.spec_json,o.provider,o.subject_key,o.payload_json,{AUTOMATION_SINGLETON_SESSION_COLUMN}
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		WHERE r.id IN (
			SELECT id FROM (
				SELECT id, definition_id,
					ROW_NUMBER() OVER (PARTITION BY definition_id ORDER BY created_at DESC, id DESC) AS rn
				FROM automation_runs
			) WHERE rn = 1
		)
	"
                );
                let runs = files.home().all(&query, [], run_with_occurrence_key)?;
                Ok(runs.into_iter().map(|r| (r.run.definition_id, r)).collect())
            })
            .await
    }

    /// The newest run of each session and of each seed, in every profile.
    pub async fn latest_automation_provenance_records(
        &self,
    ) -> Result<Vec<AutomationProvenanceRecord>> {
        self.0
            .read(|files| {
                let query = provenance_query(
                    "WHERE r.id IN (
			SELECT id FROM (
				SELECT id,
					ROW_NUMBER() OVER (PARTITION BY session_id ORDER BY created_at DESC,id DESC) AS session_rank,
					ROW_NUMBER() OVER (PARTITION BY seed_id ORDER BY created_at DESC,id DESC) AS seed_rank
				FROM automation_runs
			) WHERE session_rank=1 OR seed_rank=1
		)
		ORDER BY r.created_at DESC,r.id DESC",
                );
                Ok(files.home().all(&query, [], provenance)?)
            })
            .await
    }

    pub(crate) async fn automation_provenance_record(
        &self,
        run_id: &str,
    ) -> Result<Option<AutomationProvenanceRecord>> {
        let run_id = run_id.to_string();
        self.0
            .read(move |files| {
                let query = provenance_query("WHERE r.id=?");
                Ok(files.home().one(&query, [run_id], provenance).optional()?)
            })
            .await
    }

    pub async fn latest_automation_provenance_record_for_session(
        &self,
        session_id: &SessionID,
    ) -> Result<Option<AutomationProvenanceRecord>> {
        let session_id = session_id.to_string();
        self.0
            .read(move |files| {
                if session_id.is_empty() {
                    return Ok(None);
                }
                let query = provenance_query(
                    "WHERE r.session_id=?
		ORDER BY r.created_at DESC,r.id DESC
		LIMIT 1",
                );
                Ok(files
                    .home()
                    .one(&query, [session_id], provenance)
                    .optional()?)
            })
            .await
    }

    /// Every profile's.
    pub async fn pending_automation_runs(&self) -> Result<Vec<AutomationRun>> {
        self.0
            .read(|files| {
                let query = format!(
                    "SELECT {AUTOMATION_RUN_COLUMNS} FROM automation_runs WHERE state=? ORDER BY created_at"
                );
                Ok(files.home().all(&query, [AUTOMATION_RUN_STATE_PENDING], run)?)
            })
            .await
    }

    pub async fn automation_has_pending_run(&self, definition_id: i64) -> Result<bool> {
        self.0
            .read(move |files| has_pending_run(files.home(), definition_id))
            .await
    }

    pub async fn set_automation_run_launched(&self, id: &str, now: SystemTime) -> Result<()> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE automation_runs SET launched_at=? WHERE id=? AND launched_at=''",
                    params![golang::rfc3339(now), id],
                )?;
                Ok(())
            })
            .await
    }

    /// Whether this call ended the run. One that has ended stays as it is.
    pub async fn end_automation_command_run(
        &self,
        id: &str,
        end: AutomationCommandEnd,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let stamp = golang::rfc3339(now);
                let delivered = match end.state == AUTOMATION_RUN_STATE_DELIVERED {
                    true => &stamp[..],
                    false => "",
                };
                let changed = tx.exec(
                    "UPDATE automation_runs SET state=?,cancel_reason=?,last_error=?,exit_code=?,ended_at=?,delivered_at=?,updated_at=? WHERE id=? AND state=?",
                    params![end.state, end.cancel_reason, end.error, end.exit_code, golang::sortable(now), delivered, stamp, id, AUTOMATION_RUN_STATE_PENDING],
                )?;
                if changed > 0 {
                    files.append_home_facts(&facts)?;
                }
                tx.commit()?;
                Ok(changed > 0)
            })
            .await
    }

    /// A run that is delivered already stays as it is. One in another state is an error.
    pub async fn mark_automation_run_delivered(
        &self,
        id: &str,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let stamp = golang::rfc3339(now);
                let changed = tx.exec(
                    "
		UPDATE automation_runs
		SET state=?, last_error='', attempts=0, updated_at=?, delivered_at=?
		WHERE id=? AND state=?
	",
                    params![
                        AUTOMATION_RUN_STATE_DELIVERED,
                        stamp,
                        stamp,
                        id,
                        AUTOMATION_RUN_STATE_PENDING
                    ],
                )?;
                if changed == 0 {
                    delivered_already(&tx, &id)?;
                }
                files.append_home_facts(&facts)?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// Delivers the run and appends the event in one transaction. The answer is the event's seq, and whether it was
    /// appended now: a run that is delivered already answers with the event of its delivery.
    pub async fn mark_automation_run_delivered_with_event(
        &self,
        id: &str,
        resolved: &str,
        event: Event,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<(i64, bool)> {
        let (id, resolved) = (id.to_string(), resolved.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let stamp = golang::rfc3339(now);
                let changed = tx.exec(
                    "
		UPDATE automation_runs
		SET state=?, last_error='', attempts=0, resolved_location_json=?, updated_at=?, delivered_at=?
		WHERE id=? AND state=?
	",
                    params![
                        AUTOMATION_RUN_STATE_DELIVERED,
                        resolved,
                        stamp,
                        stamp,
                        id,
                        AUTOMATION_RUN_STATE_PENDING
                    ],
                )?;
                if changed == 0 {
                    delivered_already(&tx, &id)?;
                    let seq: Option<i64> = tx
                        .value(
                            "
			SELECT event_seq FROM garden_seed_event_sources
			WHERE source_kind='automation_run' AND source_id=? AND event_name=?
		",
                            params![id, event.name],
                        )
                        .optional()?;
                    let seq = seq.ok_or_else(|| {
                        StoreError::new(format!(
                            "automation run {id} is delivered without its {} event",
                            event.name
                        ))
                    })?;
                    files.append_home_facts(&facts)?;
                    tx.commit()?;
                    return Ok((seq, false));
                }
                let event = Event {
                    created_at: None,
                    ..event
                };
                let seq = bus::append(&tx, std::slice::from_ref(&event), now)?[0];
                tx.exec(
                    "
		INSERT INTO garden_seed_event_sources(source_kind, source_id, event_name, event_seq)
		VALUES ('automation_run', ?, ?, ?)
	",
                    params![id, event.name, seq],
                )?;
                files.append_home_facts(&facts)?;
                tx.commit()?;
                Ok((seq, true))
            })
            .await
    }

    pub async fn record_automation_run_retryable_failure(
        &self,
        id: &str,
        message: &str,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (id, message) = (id.to_string(), message.to_string());
        self.0
            .locked(move |files| {
                files.exec_with_facts(
                    "UPDATE automation_runs SET attempts=attempts+1,last_error=?,updated_at=? WHERE id=? AND state=?",
                    params![message, golang::rfc3339(now), id, AUTOMATION_RUN_STATE_PENDING],
                    &facts,
                )?;
                Ok(())
            })
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn mark_automation_run_failed(
        &self,
        id: &str,
        message: &str,
        fix: Option<AutomationRunFix>,
        release_unstarted_binding: bool,
        now: SystemTime,
        facts: Vec<Event>,
        following: Option<NewJob>,
    ) -> Result<()> {
        let id = id.to_string();
        let due = self.0.clock.now();
        let message = message.to_string();
        let first_line = bot::first_line(&message);
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let stamp = golang::rfc3339(now);
                let fix = fix.unwrap_or_default();
                tx.exec(
                    "UPDATE automation_runs SET state=?,last_error=?,fix_agent=?,fix_directory=?,updated_at=? WHERE id=?",
                    params![AUTOMATION_RUN_STATE_FAILED, message, fix.agent, fix.directory, stamp, id],
                )?;
                tx.exec(
                    "UPDATE automation_runs SET outcome=?,line=?,ended_at=? WHERE id=? AND json_extract(snapshot_json,'$.bot')<>''",
                    params![AUTOMATION_RUN_STATE_FAILED, first_line, golang::sortable(now), id],
                )?;
                if release_unstarted_binding {
                    tx.exec(
                        "
		UPDATE automation_continuity_bindings
		SET status=?,released_reason=?,released_at=?,updated_at=?
		WHERE status=? AND origin_run_id=?
		  AND NOT EXISTS (SELECT 1 FROM sessions WHERE sessions.id=automation_continuity_bindings.session_id)
	",
                        params![AUTOMATION_BINDING_STATUS_RELEASED, AUTOMATION_BINDING_RELEASED_LAUNCH_FAILED, stamp, stamp, AUTOMATION_BINDING_STATUS_ACTIVE, id],
                    )?;
                }
                if let Some(job) = following {
                    enqueue_in(&tx, job, due)?;
                }
                files.append_home_facts(&facts)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    pub async fn mark_automation_run_cancelled(
        &self,
        id: &str,
        reason: &str,
        now: SystemTime,
        facts: Vec<Event>,
        following: Option<NewJob>,
    ) -> Result<()> {
        let (id, reason) = (id.to_string(), reason.to_string());
        let due = self.0.clock.now();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                tx.exec(
                    "UPDATE automation_runs SET state=?,cancel_reason=?,updated_at=? WHERE id=?",
                    params![
                        AUTOMATION_RUN_STATE_CANCELLED,
                        reason,
                        golang::rfc3339(now),
                        id
                    ],
                )?;
                if let Some(job) = following {
                    enqueue_in(&tx, job, due)?;
                }
                files.append_home_facts(&facts)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Ended runs from before `older_than` that nothing keeps: not one of the newest `keep`, nor the start of an active
    /// thread, nor the newest chat of a bot's routine.
    pub async fn prunable_automation_runs(
        &self,
        definition_id: i64,
        keep: i64,
        older_than: SystemTime,
    ) -> Result<Vec<AutomationRun>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "
		SELECT {AUTOMATION_RUN_COLUMNS}
		FROM automation_runs
		WHERE definition_id=? AND state IN (?,?,?) AND created_at<?
		  AND id NOT IN (
			SELECT id FROM automation_runs WHERE definition_id=? ORDER BY created_at DESC LIMIT ?
		  )
		  AND id NOT IN (
			SELECT origin_run_id FROM automation_continuity_bindings
			WHERE status=? AND origin_run_id <> ''
		  )
		  AND id NOT IN (
			SELECT id FROM (
				SELECT id FROM automation_runs WHERE definition_id=? AND session_id<>'' ORDER BY created_at DESC LIMIT 1
			)
			WHERE EXISTS (SELECT 1 FROM automation_definitions WHERE id=? AND json_extract(spec_json,'$.bot')<>'')
		  )
		ORDER BY created_at
	"
                );
                let args = params![
                    definition_id,
                    AUTOMATION_RUN_STATE_DELIVERED,
                    AUTOMATION_RUN_STATE_FAILED,
                    AUTOMATION_RUN_STATE_CANCELLED,
                    golang::rfc3339(older_than),
                    definition_id,
                    keep,
                    AUTOMATION_BINDING_STATUS_ACTIVE,
                    definition_id,
                    definition_id
                ];
                Ok(files.home().all(&query, args, run)?)
            })
            .await
    }

    /// The runs that have ended, whatever their end.
    pub async fn terminal_automation_runs(&self, definition_id: i64) -> Result<Vec<AutomationRun>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "
		SELECT {AUTOMATION_RUN_COLUMNS}
		FROM automation_runs
		WHERE definition_id=? AND state IN (?,?,?)
		ORDER BY created_at
	"
                );
                let args = params![
                    definition_id,
                    AUTOMATION_RUN_STATE_DELIVERED,
                    AUTOMATION_RUN_STATE_FAILED,
                    AUTOMATION_RUN_STATE_CANCELLED
                ];
                Ok(files.home().all(&query, args, run)?)
            })
            .await
    }

    pub async fn delete_automation_run(&self, run_id: &str) -> Result<()> {
        let run_id = run_id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let occurrence_id: Option<String> = tx
                    .value("SELECT occurrence_id FROM automation_runs WHERE id=?", [&run_id])
                    .optional()?;
                let Some(occurrence_id) = occurrence_id else {
                    tx.commit()?;
                    return Ok(());
                };
                tx.exec(
                    "DELETE FROM garden_seed_event_sources WHERE source_kind='automation_run' AND source_id=?",
                    [&run_id],
                )?;
                tx.exec("DELETE FROM automation_runs WHERE id=?", [&run_id])?;
                tx.exec("DELETE FROM automation_occurrences WHERE id=?", [occurrence_id])?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    pub async fn automation_occurrence(&self, id: &str) -> Result<Option<AutomationOccurrence>> {
        let id = id.to_string();
        self.0
            .read(move |files| {
                let occurrence = |row: &Row| {
                    Ok(AutomationOccurrence {
                        id: row.get(0)?,
                        definition_id: row.get(1)?,
                        provider: row.get(2)?,
                        occurrence_key: row.get(3)?,
                        subject_key: row.get(4)?,
                        observed_at: stored_time(row, 5)?,
                        payload_json: row.get(6)?,
                        created_at: stored_time(row, 7)?,
                    })
                };
                let query = "SELECT id,definition_id,provider,occurrence_key,subject_key,observed_at,payload_json,created_at FROM automation_occurrences WHERE id=?";
                Ok(files.home().one(query, [id], occurrence).optional()?)
            })
            .await
    }
}

fn delivered_already(conn: &Connection, id: &str) -> Result<()> {
    let state: String = conn.value("SELECT state FROM automation_runs WHERE id=?", [id])?;
    match state == AUTOMATION_RUN_STATE_DELIVERED {
        true => Ok(()),
        false => Err(StoreError::new(format!(
            "automation run {id} is {state}, not pending"
        ))),
    }
}
