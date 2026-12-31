use std::collections::HashMap;
use std::ops::ControlFlow;

use attn_protocol::{LaunchStep, Session, SessionID};
use attn_rt::bus::Event;
use attn_rt::{gojson, golang};
use rusqlite::{Connection, params};

use crate::bus;
use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// What starts a session that is not there yet: the request as JSON, and the steps until it runs.
#[derive(Debug, Clone, Default)]
pub struct SessionLaunch {
    pub request: String,
    pub steps: Vec<LaunchStep>,
}

fn decode_steps(raw: &str) -> Result<Vec<LaunchStep>> {
    let steps: Option<Vec<Option<LaunchStep>>> = gojson::parse(raw.as_bytes())?;
    let steps = steps.unwrap_or_default().into_iter();
    Ok(steps.map(Option::unwrap_or_default).collect())
}

fn read_session_launch(conn: &Connection, id: &str) -> Result<SessionLaunch> {
    let (request, steps): (String, String) = conn.one(
        "SELECT request, steps FROM session_launches WHERE session_id = ?",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let steps = decode_steps(&steps).doing(|| "decode launch steps")?;
    Ok(SessionLaunch { request, steps })
}

impl Store {
    /// Adds the session together with its launch. The answer is that of `add_checked`.
    pub async fn add_with_launch_unless_teardown(
        &self,
        session: Session,
        user_label: &str,
        launch: SessionLaunch,
        facts: Vec<Event>,
    ) -> Result<Session> {
        let label = user_label.to_string();
        let add = move |files: &mut Files| {
            let steps = golang::json(&launch.steps)?;
            let tx = files.begin()?;
            let session = files.add_checked_in(&tx, session, &label, true)?;
            let now = files.store.clock.wall();
            let stamp = golang::rfc3339_nano(now);
            tx.exec(
                "INSERT INTO session_launches (session_id, request, steps, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(session_id) DO UPDATE SET request = excluded.request, steps = excluded.steps, updated_at = excluded.updated_at",
                [
                    session.id.as_str(),
                    &launch.request,
                    &steps,
                    &stamp,
                    &stamp,
                ],
            )?;
            bus::append(&tx, &facts, now)?;
            tx.commit()?;
            Ok(session)
        };
        self.0.locked(add).await
    }

    pub async fn session_launch(&self, id: &str) -> Option<SessionLaunch> {
        let failed = format!("read the launch of session {id}");
        let id = id.to_string();
        let read = move |files: &Files| match read_session_launch(files.home(), &id) {
            Err(err) if err.is(Kind::NoRows) => Ok(None),
            read => read.map(Some),
        };
        self.0.or_log(failed, self.0.read(read).await)
    }

    /// Every launch that can be read. The log tells of the others.
    pub async fn session_launches(&self) -> HashMap<SessionID, SessionLaunch> {
        let read = |files: &Files| {
            let mut launches = HashMap::new();
            let query = "SELECT session_id, request, steps FROM session_launches";
            files.home().each(query, [], |row| {
                let columns =
                    || Ok::<_, rusqlite::Error>((row.scalar(0)?, row.get(1)?, row.get(2)?));
                let (id, request, steps): (SessionID, String, String) = match columns() {
                    Ok(columns) => columns,
                    Err(err) => {
                        files.store.log(format!("read session launches: {err}"));
                        return ControlFlow::Break(());
                    }
                };
                match decode_steps(&steps) {
                    Ok(steps) => drop(launches.insert(id, SessionLaunch { request, steps })),
                    Err(err) => files
                        .store
                        .log(format!("decode the launch steps of session {id}: {err}")),
                }
                ControlFlow::Continue(())
            })?;
            Ok(launches)
        };
        self.0
            .or_log("read session launches", self.0.read(read).await)
    }

    pub async fn set_launch_step(
        &self,
        id: &str,
        index: i64,
        step: LaunchStep,
        facts: Vec<Event>,
    ) -> Result<()> {
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let tx = files.begin()?;
            let mut launch = read_session_launch(&tx, &id)
                .doing(|| format!("read the launch of session {id}"))?;
            let at = usize::try_from(index).ok();
            let Some(stored) = at.and_then(|at| launch.steps.get_mut(at)) else {
                let refusal = format!("launch of session {id} has no step {index}");
                return Err(StoreError::new(refusal));
            };
            *stored = step;
            let steps = golang::json(&launch.steps)?;
            let now = files.store.clock.wall();
            tx.exec(
                "UPDATE session_launches SET steps = ?, updated_at = ? WHERE session_id = ?",
                [&steps, &golang::rfc3339_nano(now), &id],
            )?;
            bus::append(&tx, &facts, now)?;
            Ok(tx.commit()?)
        };
        self.0.locked(set).await
    }

    pub async fn set_launch_request(&self, id: &str, request: &str) -> Result<()> {
        let (id, request) = (id.to_string(), request.to_string());
        let set = move |files: &mut Files| {
            let changed = files.home().exec(
                "UPDATE session_launches SET request = ?, updated_at = ? WHERE session_id = ?",
                params![request, golang::rfc3339_nano(files.store.clock.wall()), id],
            )?;
            if changed == 0 {
                return Err(StoreError::new(format!("session {id} has no launch")));
            }
            Ok(())
        };
        self.0.locked(set).await
    }

    /// Whether there was a launch. Only then the facts are in the log.
    pub async fn remove_session_launch(&self, id: &str, facts: Vec<Event>) -> Result<bool> {
        let id = id.to_string();
        let remove = move |files: &mut Files| {
            let query = "DELETE FROM session_launches WHERE session_id = ?";
            if facts.is_empty() {
                return Ok(files.home().exec(query, [&id])? > 0);
            }
            let tx = files.begin()?;
            let removed = tx.exec(query, [&id])? > 0;
            if removed {
                bus::append(&tx, &facts, files.store.clock.wall())?;
            }
            tx.commit()?;
            Ok(removed)
        };
        self.0.locked(remove).await
    }

    /// The open sessions that have a launch, the oldest launch first.
    pub async fn unfinished_launches(&self) -> Vec<SessionID> {
        let read = |files: &Files| {
            let mut ids = Vec::new();
            files.home().each(
                "SELECT l.session_id FROM session_launches l JOIN sessions s ON s.id = l.session_id
		WHERE s.closed_at = '' ORDER BY l.created_at, l.session_id",
                [],
                |row| match row.scalar(0) {
                    Ok(id) => {
                        ids.push(id);
                        ControlFlow::Continue(())
                    }
                    Err(err) => {
                        files.store.log(format!("read unfinished launches: {err}"));
                        ControlFlow::Break(())
                    }
                },
            )?;
            Ok(ids)
        };
        self.0
            .or_log("read unfinished launches", self.0.read(read).await)
    }
}
