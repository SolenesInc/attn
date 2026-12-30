use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::{Doing, Result};
use crate::files::Files;
use crate::sql::{Row, Sql};
use crate::store::Store;

pub const UPDATE_REQUEST_PENDING: &str = "pending";
pub const UPDATE_REQUEST_STARTED: &str = "started";
pub const UPDATE_REQUEST_DECLINED: &str = "declined";

pub const UPDATE_OUTPOST_STAGING: &str = "staging";
pub const UPDATE_OUTPOST_STAGED: &str = "staged";
pub const UPDATE_OUTPOST_SKIPPED: &str = "skipped";
pub const UPDATE_OUTPOST_FAILED: &str = "failed";
pub const UPDATE_OUTPOST_SWITCHING: &str = "switching";
pub const UPDATE_OUTPOST_DONE: &str = "done";

pub const UPDATE_ROLE_HOME: &str = "home";
pub const UPDATE_ROLE_APP_MACHINE: &str = "app_machine";
pub const UPDATE_ROLE_OUTPOST: &str = "outpost";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateRun {
    pub id: String,
    pub target_build: String,
    pub install_kind: String,
    pub phase: String,
    pub outcome: String,
    pub log_path: String,
    pub created_at: Option<SystemTime>,
    pub finished_at: Option<SystemTime>,
    pub requesters: Vec<String>,
    pub outposts: Vec<UpdateRunOutpost>,
}

impl UpdateRun {
    pub fn open(&self) -> bool {
        self.finished_at.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpdateRunOutpost {
    pub id: String,
    pub name: String,
    pub role: String,
    pub state: String,
    pub detail: String,
    pub build: String,
    pub reason: String,
    pub action: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpdateRequest {
    pub id: String,
    pub profile_id: String,
    pub requester: String,
    pub reason: String,
    pub notification_id: String,
}

/// Go's time.Parse with sortableTimeFormat, which reads no other shape.
fn parse_update_run_time(text: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(text)
        .filter(|at| golang::sortable(*at) == text && *at != golang::zero_time())
}

fn stored_run(row: &Row) -> rusqlite::Result<UpdateRun> {
    let (created, finished): (String, String) = (row.get(6)?, row.get(7)?);
    Ok(UpdateRun {
        id: row.get(0)?,
        target_build: row.get(1)?,
        install_kind: row.get(2)?,
        phase: row.get(3)?,
        outcome: row.get(4)?,
        log_path: row.get(5)?,
        created_at: parse_update_run_time(&created),
        finished_at: parse_update_run_time(&finished),
        ..UpdateRun::default()
    })
}

fn update_run_outposts(home: &Connection, run_id: &str) -> Result<Vec<UpdateRunOutpost>> {
    let query = "SELECT outpost_id, name, role, state, detail, build, reason, action FROM update_run_outposts WHERE run_id = ?
		 ORDER BY CASE role WHEN 'home' THEN 0 WHEN 'app_machine' THEN 1 ELSE 2 END, name, outpost_id";
    let outpost = |row: &Row| {
        Ok(UpdateRunOutpost {
            id: row.get(0)?,
            name: row.get(1)?,
            role: row.get(2)?,
            state: row.get(3)?,
            detail: row.get(4)?,
            build: row.get(5)?,
            reason: row.get(6)?,
            action: row.get(7)?,
        })
    };
    home.all(query, [run_id], outpost)
        .doing(|| "store: update run outposts")
}

fn update_run_requesters(home: &Connection, run_id: &str) -> Result<Vec<String>> {
    let query = "SELECT DISTINCT requester FROM update_requests WHERE run_id = ? AND requester != '' ORDER BY requester";
    home.column(query, [run_id])
        .doing(|| "store: update run requesters")
}

impl Store {
    pub async fn create_update_run(
        &self,
        id: &str,
        install_kind: &str,
        phase: &str,
        log_path: &str,
        now: SystemTime,
    ) -> Result<UpdateRun> {
        let run = UpdateRun {
            id: id.into(),
            install_kind: install_kind.into(),
            phase: phase.into(),
            log_path: log_path.into(),
            created_at: Some(now).filter(|now| *now != golang::zero_time()),
            ..UpdateRun::default()
        };
        let create = move |files: &Files| {
            files
                .home()
                .exec(
                    "INSERT INTO update_runs (id, install_kind, phase, log_path, created_at) VALUES (?, ?, ?, ?, ?)",
                    [&run.id, &run.install_kind, &run.phase, &run.log_path, &golang::sortable(now)],
                )
                .doing(|| "store: create update run")?;
            Ok(run)
        };
        self.0.unlocked_write(create).await
    }

    pub async fn set_update_run_phase(
        &self,
        id: &str,
        phase: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let args = [phase, id].map(str::to_string);
        let set = move |files: &Files| {
            let query = "UPDATE update_runs SET phase = ? WHERE id = ?";
            files.exec_with_facts(query, args, &facts)?;
            Ok(())
        };
        self.0.locked(move |files| set(files)).await
    }

    pub async fn set_update_run_target(&self, id: &str, target: &str) -> Result<()> {
        let args = [target, id].map(str::to_string);
        let set = move |files: &Files| {
            let query = "UPDATE update_runs SET target_build = ? WHERE id = ?";
            files.home().exec(query, args)?;
            Ok(())
        };
        self.0.unlocked_write(set).await
    }

    pub async fn finish_update_run(
        &self,
        id: &str,
        phase: &str,
        outcome: &str,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (id, phase, outcome) = (id.to_string(), phase.to_string(), outcome.to_string());
        let finish = move |files: &Files| {
            files.exec_with_facts(
                "UPDATE update_runs SET phase = ?, outcome = ?, finished_at = ? WHERE id = ?",
                [&phase, &outcome, &golang::sortable(now), &id],
                &facts,
            )?;
            Ok(())
        };
        self.0.locked(move |files| finish(files)).await
    }

    /// The newest run with its outposts and who asked for it.
    pub async fn latest_update_run(&self) -> Result<Option<UpdateRun>> {
        let latest = |home: &Connection| {
            let query = "SELECT id, target_build, install_kind, phase, outcome, log_path, created_at, finished_at
		 FROM update_runs ORDER BY created_at DESC, id DESC LIMIT 1";
            let found = home.one(query, [], stored_run).optional();
            let Some(mut run) = found.doing(|| "store: latest update run")? else {
                return Ok(None);
            };
            run.requesters = update_run_requesters(home, &run.id)?;
            run.outposts = update_run_outposts(home, &run.id)?;
            Ok(Some(run))
        };
        self.0.unlocked_read(latest).await
    }

    pub async fn set_update_run_outpost(
        &self,
        run_id: &str,
        outpost: UpdateRunOutpost,
        facts: Vec<Event>,
    ) -> Result<()> {
        let run_id = run_id.to_string();
        let set = move |files: &Files| {
            let role = match outpost.role.as_str() {
                "" => UPDATE_ROLE_OUTPOST,
                role => role,
            };
            files
                .exec_with_facts(
                    "INSERT INTO update_run_outposts (run_id, outpost_id, name, role, state, detail, build, reason, action) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT (run_id, outpost_id) DO UPDATE SET name = excluded.name, role = excluded.role, state = excluded.state, detail = excluded.detail, build = excluded.build, reason = excluded.reason, action = excluded.action",
                    params![
                        run_id,
                        outpost.id,
                        outpost.name,
                        role,
                        outpost.state,
                        outpost.detail,
                        outpost.build,
                        outpost.reason,
                        outpost.action
                    ],
                    &facts,
                )
                .doing(|| "store: set update run outpost")?;
            Ok(())
        };
        self.0.locked(move |files| set(files)).await
    }

    pub async fn add_update_request(
        &self,
        request: UpdateRequest,
        state: &str,
        run_id: &str,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (state, run_id) = (state.to_string(), run_id.to_string());
        let add = move |files: &Files| {
            files
                .exec_with_facts(
                    "INSERT INTO update_requests (id, profile_id, requester, reason, state, run_id, notification_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    [
                        &request.id,
                        &request.profile_id,
                        &request.requester,
                        &request.reason,
                        &state,
                        &run_id,
                        &request.notification_id,
                        &golang::sortable(now),
                    ],
                    &facts,
                )
                .doing(|| "store: add update request")?;
            Ok(())
        };
        self.0.locked(move |files| add(files)).await
    }

    /// Those of all profiles.
    pub async fn pending_update_requests(&self) -> Result<Vec<UpdateRequest>> {
        let pending = |home: &Connection| {
            let query = "SELECT id, profile_id, requester, reason, notification_id FROM update_requests WHERE state = ? ORDER BY created_at, id";
            let request = |row: &Row| {
                Ok(UpdateRequest {
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    requester: row.get(2)?,
                    reason: row.get(3)?,
                    notification_id: row.get(4)?,
                })
            };
            home.all(query, [UPDATE_REQUEST_PENDING], request)
                .doing(|| "store: pending update requests")
        };
        self.0.unlocked_read(pending).await
    }

    /// Puts the pending requests of all profiles on the run.
    pub async fn attach_pending_update_requests(
        &self,
        run_id: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let run_id = run_id.to_string();
        let attach = move |files: &Files| {
            files.exec_with_facts(
                "UPDATE update_requests SET state = ?, run_id = ? WHERE state = ?",
                [UPDATE_REQUEST_STARTED, &run_id, UPDATE_REQUEST_PENDING],
                &facts,
            )?;
            Ok(())
        };
        self.0.locked(move |files| attach(files)).await
    }

    pub(crate) async fn decline_pending_update_requests(&self, profile_id: &str) -> Result<()> {
        let profile_id = profile_id.to_string();
        let decline = move |files: &Files| {
            files.home().exec(
                "UPDATE update_requests SET state = ? WHERE state = ? AND profile_id = ?",
                [UPDATE_REQUEST_DECLINED, UPDATE_REQUEST_PENDING, &profile_id],
            )?;
            Ok(())
        };
        self.0.unlocked_write(decline).await
    }
}
