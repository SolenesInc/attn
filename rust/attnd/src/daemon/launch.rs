use std::sync::Arc;

use attn_foundation::config;
use attn_garden::layouttree::{DIRECTION_HORIZONTAL, DIRECTION_VERTICAL};
use attn_protocol::{AttachSessionMessage, SpawnSessionMessage};
use attn_rt::bus::Event;
use attn_rt::files::{self, Fs};
use attn_rt::receive::From;
use attn_rt::{CancelCtx, golang, pausepoint};
use serde_json::json;

use super::Daemon;
use super::projections::*;
use super::websocket::WsClient;
use crate::pausepoints;
use crate::ptybackend::SpawnOptions;
use crate::store::{LaunchPlace, LaunchStep, Placed, Session, now};

const MAX_PTY_DIM_VALUE: i64 = 65535;

/// What tells the attn commands in a terminal which daemon, data and run they belong to.
fn run_env(fs: &Fs, lifecycle: &str) -> Vec<String> {
    let data_dir = config::data_dir();
    let routes = [
        ("ATTN_INSTANCE", config::instance()),
        ("ATTN_DB_PATH", config::db_path()),
        ("ATTN_SOCKET_PATH", config::socket_path()),
        ("ATTN_WS_PORT", config::ws_port(fs)),
        ("ATTN_CONFIG_PATH", config::config_path()),
        ("ATTN_PLUGIN_DIR", config::plugin_dir()),
        ("ATTN_RUNTIME_LIFECYCLE", lifecycle.into()),
    ];
    let mut env = config::session_marker_env(fs, &data_dir).to_vec();
    env.push(format!("ATTN_DATA_DIR={data_dir}"));
    env.extend(routes.map(|(name, value)| format!("{name}={value}")));
    env
}

struct SpawnRequest {
    session: Session,
    terminal: String,
    place: LaunchPlace,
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
        let asked = m.placement.clone().unwrap_or_default();
        let given = |field: Option<String>| field.unwrap_or_default().trim().to_string();
        for (field, held) in [
            ("ask_id", !given(asked.ask_id).is_empty()),
            ("move_check", !given(asked.move_check).is_empty()),
            ("chat_sign_in", asked.chat_sign_in.is_some()),
        ] {
            if held {
                return Err(format!(
                    "a terminal held by {field} is not converted: this daemon places shells on desktops only"
                ));
            }
        }
        let place = LaunchPlace {
            desktop_id: given(asked.desktop_id),
            anchor_pane_id: given(asked.anchor_pane_id),
            direction: match asked.direction.as_deref() {
                Some(DIRECTION_HORIZONTAL) => DIRECTION_HORIZONTAL,
                _ => DIRECTION_VERTICAL,
            },
        };
        Ok(SpawnRequest {
            session,
            terminal: uuid::Uuid::new_v4().to_string(),
            place,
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
        let mut step = launch_step("running");
        step.started_at = Some(golang::rfc3339_nano(now()));
        self.mark_launch_step(id, step.clone()).await;
        if let Err(err) = self.run_launch(&run.ctx, &request).await {
            if !self.lifecycles.closing(id) {
                self.fail_launch_step(id, step, &err).await;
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
            && let Err(err) = self
                .store
                .discard_spawn_session(&session.id, Vec::new())
                .await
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
                request.place.clone(),
                session.label.clone(),
            )
            .await
            .map_err(|err| {
                format!(
                    "cannot place session {} in profile {}: {err}",
                    session.id, session.profile_id
                )
            })?;
        self.publish_fact(SESSION_REGISTERED, &session.id).await;
        self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, &placed.profile_id)
            .await;
        self.send_arrangement(client, &session.id).await;
        Ok(placed)
    }

    pub async fn fail_launch_step(&self, id: &str, mut step: LaunchStep, err: &str) {
        step.state = "failed".into();
        step.error = Some(err.into());
        step.finished_at = Some(golang::rfc3339_nano(now()));
        self.mark_launch_step(id, step).await;
    }

    async fn mark_launch_step(&self, id: &str, step: LaunchStep) {
        match self
            .store
            .set_launch_step(id, step, vec![Event::new(SESSION_LAUNCH_CHANGED, id)])
            .await
        {
            Ok(()) => self.announce_committed().await,
            Err(err) => self.logf(&format!("launch of {id}: {err}")),
        }
    }

    async fn run_launch(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: &SpawnRequest,
    ) -> Result<(), String> {
        let id = &request.session.id;
        self.start_on_machine(
            ctx,
            id,
            &request.terminal,
            &request.session.directory,
            request.cols,
            request.rows,
        )
        .await?;
        self.end_launch(id).await;
        self.publish_fact(SESSION_TERMINAL_BUILD_CHANGED, id).await;
        Ok(())
    }

    pub async fn end_launch(&self, id: &str) {
        match self
            .store
            .remove_session_launch(id, vec![Event::new(SESSION_LAUNCH_CHANGED, id)])
            .await
        {
            Ok(_) => self.announce_committed().await,
            Err(err) => self.logf(&format!("launch of {id}: {err}")),
        }
        if let Err(err) = self.store.mark_launched(id, true).await {
            self.logf(&format!("recording the launch of {id}: {err}"));
        }
    }

    async fn run_env(&self, lifecycle: &str) -> Vec<String> {
        let lifecycle = lifecycle.to_string();
        files::run(move |fs| run_env(fs, &lifecycle)).await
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
        let lifecycle_id = uuid::Uuid::new_v4().to_string();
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
            daemon_env: self.run_env(&lifecycle_id).await,
            lifecycle_id,
            login_shell_env: Vec::new(),
        };
        if let Err(err) = self.backend.spawn(ctx, options).await {
            self.terminals.unexpect(terminal);
            return Err(err.to_string());
        }
        self.terminals.note_started(terminal);
        pausepoint::at(pausepoints::LAUNCH_TERMINAL_STARTED).await;
        if let Err(err) = self.commit_started_terminal(ctx, id).await {
            return Err(self.stop_uncommitted_terminal(id, terminal, err).await);
        }
        self.session_monitors.resolve_soon(id);
        self.announce_committed().await;
        Ok(())
    }

    async fn commit_started_terminal(&self, ctx: &CancelCtx, id: &str) -> Result<(), String> {
        if let Some(err) = ctx.err() {
            return Err(err.to_string());
        }
        let facts = vec![Event::new(SESSION_TITLE_CHANGED, id)];
        match self
            .store
            .save_session_runtime(id, "idle", true, None, facts)
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("spawned session {id} is no longer open")),
            Err(err) => Err(err.to_string()),
        }
    }

    /// A shell that runs while no session holds it would run for ever.
    async fn stop_uncommitted_terminal(&self, id: &str, terminal: &str, why: String) -> String {
        let stopped = self
            .terminate_session_runtime_checked(id, &[terminal.to_string()])
            .await;
        self.terminals.unexpect(terminal);
        match stopped {
            Ok(()) => why,
            Err(err) => format!("{why}; clean up spawned runtime: {err}"),
        }
    }

    pub async fn revive_session_for_attach(
        self: &Arc<Self>,
        terminal: &str,
        m: &AttachSessionMessage,
    ) -> Result<(), String> {
        let (cols, rows) = geometry(m.cols.unwrap_or(0), m.rows.unwrap_or(0))
            .map_err(|_| "revive requires pty geometry".to_string())?;
        pausepoint::at(pausepoints::ATTACH_REVIVE_PENDING).await;
        self.revive(terminal, cols, rows).await
    }

    pub async fn revive(
        self: &Arc<Self>,
        terminal: &str,
        cols: u16,
        rows: u16,
    ) -> Result<(), String> {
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
        if session.agent != "shell" {
            return Err(format!(
                "agent {:?} is not converted: this daemon starts shells only",
                session.agent
            ));
        }
        if session.state != "recoverable" {
            return Err("session not recoverable".into());
        }
        self.start_on_machine(&run.ctx, &id, terminal, &session.directory, cols, rows)
            .await?;
        self.publish_fact_with(SESSION_RESPAWNED, &id, &json!({"terminal": terminal}))
            .await;
        Ok(())
    }
}
