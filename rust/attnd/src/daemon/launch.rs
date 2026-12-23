use std::sync::Arc;

use attn_protocol::{AttachSessionMessage, SpawnSessionMessage};
use attn_rt::receive::From;
use attn_rt::{CancelCtx, golang, pausepoint};
use serde_json::json;

use super::Daemon;
use super::projections::*;
use super::websocket::WsClient;
use crate::pausepoints;
use crate::ptybackend::SpawnOptions;
use crate::store::{BusEvent, LaunchStep, Placed, Session, now};

const MAX_PTY_DIM_VALUE: i64 = 65535;

struct SpawnRequest {
    session: Session,
    terminal: String,
    desktop_id: Option<String>,
    cols: u16,
    rows: u16,
}

fn launch_step(state: &str) -> LaunchStep {
    LaunchStep {
        kind: "terminal".into(),
        label: "Start the shell".into(),
        state: state.into(),
        ..Default::default()
    }
}

fn expand_home(cwd: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match cwd.trim().strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        _ => cwd.to_string(),
    }
}

fn geometry(cols: i64, rows: i64) -> Result<(u16, u16), String> {
    let valid = 1..=MAX_PTY_DIM_VALUE;
    if !valid.contains(&cols) || !valid.contains(&rows) {
        return Err(format!(
            "invalid terminal size cols={cols} rows={rows} (expected 1..{MAX_PTY_DIM_VALUE})"
        ));
    }
    Ok((cols as u16, rows as u16))
}

impl Daemon {
    pub async fn spawn_session(self: Arc<Self>, from: From<Self>, m: SpawnSessionMessage) {
        let (client, id) = (&from.client, m.id.trim());
        match self.run_spawn_pipeline(&from, id, &m).await {
            Ok(placed) => self.send_to_client(client, &json!({"event": "spawn_result", "id": id, "success": true, "desktop_id": placed.desktop_id, "pane_id": placed.pane_id})),
            Err(err) => self.send_to_client(client, &json!({"event": "spawn_result", "id": id, "success": false, "error": err})),
        };
    }

    fn normalize_spawn_request(
        selected: &str,
        id: &str,
        m: &SpawnSessionMessage,
    ) -> Result<SpawnRequest, String> {
        let agent = m.agent.trim().to_ascii_lowercase();
        if agent != "shell" {
            return Err(format!(
                "agent {agent:?} is not converted: this daemon starts shells only"
            ));
        }
        if m.command
            .as_deref()
            .is_some_and(|command| !command.is_empty())
        {
            return Err(
                "a command terminal is not converted: this daemon starts shells only".into(),
            );
        }
        if id.is_empty() {
            return Err("spawn_session is missing a session id".into());
        }
        let (cols, rows) = geometry(m.cols, m.rows)?;
        let directory = expand_home(&m.cwd);
        let profile_id = if m.profile_id.trim().is_empty() {
            selected
        } else {
            &m.profile_id
        }
        .to_string();
        let session = Session {
            id: id.into(),
            label: m.label.clone().unwrap_or_default(),
            directory,
            agent,
            kind: "terminal".into(),
            profile_id,
            ..Default::default()
        };
        let desktop_id = m
            .placement
            .as_ref()
            .and_then(|placement| placement.desktop_id.clone())
            .filter(|desktop| !desktop.is_empty());
        Ok(SpawnRequest {
            session,
            terminal: uuid::Uuid::new_v4().to_string(),
            desktop_id,
            cols,
            rows,
        })
    }

    async fn run_spawn_pipeline(
        self: &Arc<Self>,
        from: &From<Self>,
        id: &str,
        m: &SpawnSessionMessage,
    ) -> Result<Placed, String> {
        let (client, request) = (
            &from.client,
            Self::normalize_spawn_request(&from.profile, id, m)?,
        );
        let _gate = self.lifecycles.lock(id).await;
        let run = self.lifecycles.begin_launch(self.life.ctx(), id)?;
        let placed = self.begin_launch(client, &request).await?;
        if let Err(err) = self.run_launch(&run.ctx, &request).await {
            if !self.lifecycles.closing(id) {
                let mut failed = launch_step("failed");
                failed.error = Some(err.clone());
                self.mark_launch_step(id, failed).await;
            }
            return Err(err);
        }
        drop(run);
        Ok(placed)
    }

    async fn begin_launch(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        request: &SpawnRequest,
    ) -> Result<Placed, String> {
        let session = &request.session;
        self.store
            .add_with_launch(session.clone(), vec![launch_step("pending")])
            .await
            .map_err(|err| format!("persist the launch of session {}: {err}", session.id))?;
        pausepoint::at(pausepoints::LAUNCH_SESSION_STORED).await;
        let placed = self
            .holding_arrangements(client, self.place_announcing(client, request))
            .await;
        if placed.is_err()
            && let Err(err) = self.store.discard_spawn_session(&session.id).await
        {
            self.logf(&format!("discarding session {}: {err}", session.id));
        }
        placed
    }

    async fn place_announcing(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        request: &SpawnRequest,
    ) -> Result<Placed, String> {
        let session = &request.session;
        let placed = self
            .store
            .place_launched_session(
                &session.id,
                &request.terminal,
                request.desktop_id.clone(),
                session.label.clone(),
            )
            .await
            .map_err(|err| {
                format!(
                    "cannot place session {} in profile {}: {err}",
                    session.id, session.profile_id
                )
            })?;
        self.publish_fact(SESSION_REGISTERED, &session.id, None)
            .await;
        self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, &placed.profile_id, None)
            .await;
        self.send_arrangement(client, &session.id).await;
        Ok(placed)
    }

    async fn mark_launch_step(&self, id: &str, step: LaunchStep) {
        match self
            .store
            .set_launch_step(id, step, vec![BusEvent::new(SESSION_LAUNCH_CHANGED, id)])
            .await
        {
            Ok(()) => self.bus.announce().await,
            Err(err) => self.logf(&format!("launch of {id}: {err}")),
        }
    }

    async fn run_launch(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: &SpawnRequest,
    ) -> Result<(), String> {
        let id = &request.session.id;
        let mut running = launch_step("running");
        running.started_at = Some(golang::rfc3339_nano(now()));
        self.mark_launch_step(id, running).await;
        self.start_on_machine(
            ctx,
            id,
            &request.terminal,
            &request.session.directory,
            request.cols,
            request.rows,
        )
        .await?;
        match self
            .store
            .remove_session_launch(id, vec![BusEvent::new(SESSION_LAUNCH_CHANGED, id)])
            .await
        {
            Ok(_) => self.bus.announce().await,
            Err(err) => self.logf(&format!("launch of {id}: {err}")),
        }
        if let Err(err) = self.store.mark_launched(id, true).await {
            self.logf(&format!("recording the launch of {id}: {err}"));
        }
        self.publish_fact(SESSION_TERMINAL_BUILD_CHANGED, id, None)
            .await;
        Ok(())
    }

    async fn start_on_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        terminal: &str,
        cwd: &str,
        cols: u16,
        rows: u16,
    ) -> Result<(), String> {
        pausepoint::at(pausepoints::TERMINAL_STARTING).await;
        if let Some(err) = ctx.err() {
            return Err(err.to_string());
        }
        self.session_monitors.restart(id);
        self.terminals.expect(terminal, id);
        pausepoint::at(pausepoints::AGENT_LAUNCH_ACTIVATING).await;
        let options = SpawnOptions {
            host_name: String::new(),
            id: terminal.into(),
            cwd: cwd.into(),
            agent: "shell".into(),
            label: String::new(),
            cols,
            rows,
            theme: self.terminal_theme(),
            shell: String::new(),
            daemon_env: Vec::new(),
            lifecycle_id: uuid::Uuid::new_v4().to_string(),
            login_shell_env: Vec::new(),
        };
        if let Err(err) = self.backend.spawn(ctx, options).await {
            self.terminals.unexpect(terminal);
            return Err(err.to_string());
        }
        pausepoint::at(pausepoints::LAUNCH_TERMINAL_STARTED).await;
        let facts = vec![BusEvent::new(SESSION_TITLE_CHANGED, id)];
        match self
            .store
            .save_session_runtime(id, "idle", true, None, facts)
            .await
        {
            Ok(true) => {
                self.session_monitors.resolve_soon(id);
                self.bus.announce().await;
            }
            Ok(false) => return Err(format!("session {id} is closed")),
            Err(err) => return Err(err.to_string()),
        }
        Ok(())
    }

    pub async fn revive_session_for_attach(
        self: &Arc<Self>,
        terminal: &str,
        m: &AttachSessionMessage,
    ) -> Result<(), String> {
        let (cols, rows) = geometry(m.cols.unwrap_or(0), m.rows.unwrap_or(0))
            .map_err(|_| "revive requires pty geometry".to_string())?;
        pausepoint::at(pausepoints::ATTACH_REVIVE_PENDING).await;
        let id = self
            .terminals
            .showing(terminal)
            .ok_or("session not recoverable")?;
        let _gate = self.lifecycles.lock(&id).await;
        let run = self.lifecycles.begin_launch(self.life.ctx(), &id)?;
        let session = self
            .store
            .get(&id)
            .await
            .map_err(|err| err.to_string())?
            .ok_or("session not recoverable")?;
        if self.backend.runtime_lifecycle(terminal).is_some() {
            return Ok(());
        }
        if session.state != "recoverable" {
            return Err("session not recoverable".into());
        }
        self.start_on_machine(&run.ctx, &id, terminal, &session.directory, cols, rows)
            .await
    }
}
