use std::sync::Arc;

use attn_foundation::config;
use attn_garden::layouttree::{DIRECTION_HORIZONTAL, DIRECTION_VERTICAL};
use attn_garden::profiles::{PANE_KIND_AGENT, PANE_STATUS_READY};
use attn_protocol::{AttachSessionMessage, LaunchStep, Session, SpawnSessionMessage};
use attn_rt::bus::Event;
use attn_rt::files::{self, Fs};
use attn_rt::receive::{Beside, Denied, From, Recovery, Refusal, Rules, within_profile};
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::{LaunchIntent, SessionLaunch, SessionPlacementRequest};
use attn_terminals::ptybackend::SpawnOptions;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::daemon::facts::*;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};
use crate::pausepoints;
use crate::sessions::session_lifecycle::SessionPhase;

const MAX_PTY_DIM_VALUE: i64 = 65535;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::spawn_session,
        Beside,
        within_profile(|d: &Daemon, profile, m: &SpawnSessionMessage| {
            Box::pin(d.allow_spawn(profile, m))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_spawn),
            ..Rules::default()
        },
    );
}

/// What tells the attn commands in a terminal which daemon and data they belong to.
pub fn spawn_routing_env(fs: &Fs) -> Vec<String> {
    let data_dir = config::data_dir();
    let routes = [
        ("ATTN_INSTANCE", config::instance()),
        ("ATTN_DB_PATH", config::db_path()),
        ("ATTN_SOCKET_PATH", config::socket_path()),
        ("ATTN_WS_PORT", config::ws_port(fs)),
        ("ATTN_CONFIG_PATH", config::config_path()),
        ("ATTN_PLUGIN_DIR", config::plugin_dir()),
    ];
    let mut env = config::session_marker_env(fs, &data_dir).to_vec();
    env.push(format!("ATTN_DATA_DIR={data_dir}"));
    env.extend(routes.map(|(name, value)| format!("{name}={value}")));
    env
}

fn run_env(fs: &Fs, lifecycle: &str) -> Vec<String> {
    let mut env = spawn_routing_env(fs);
    env.push(format!("ATTN_RUNTIME_LIFECYCLE={lifecycle}"));
    env
}

/// What Go keeps of a start in the launch's row, to start it again from.
#[derive(Serialize, Deserialize)]
struct LaunchRequest {
    spawn: SpawnSessionMessage,
    policy: LaunchPolicy,
    #[serde(default, skip_serializing)]
    worktree: Option<MadeWorktree>,
}

#[derive(Serialize, Deserialize)]
struct LaunchPolicy {
    #[serde(default)]
    user_started: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct MadeWorktree {
    path: String,
    shared: bool,
}

pub fn wire_launch(stored: SessionLaunch) -> attn_protocol::SessionLaunch {
    let mut launch = attn_protocol::SessionLaunch {
        steps: stored.steps,
        ..Default::default()
    };
    if let Ok(LaunchRequest {
        spawn, worktree, ..
    }) = serde_json::from_str(&stored.request)
    {
        let here = spawn.host.as_deref().unwrap_or_default().is_empty();
        let made = worktree.filter(|made| here && !made.path.is_empty() && !made.shared);
        launch.cwd = Some(spawn.cwd);
        launch.worktree = spawn.worktree;
        launch.repository = spawn.repository;
        launch.made_worktree = made.map(|made| made.path);
    }
    launch
}

struct Placed {
    desktop_id: String,
    pane_id: String,
}

struct SpawnRequest {
    session: Session,
    label: String,
    launch: LaunchRequest,
    place: SessionPlacementRequest,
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
        let label = m.label.clone().unwrap_or_default();
        let session = Session {
            id: id.into(),
            label: label.clone(),
            directory,
            agent,
            kind: "terminal".into(),
            profile_id: profile_id.clone(),
            priority: m.priority.filter(|priority| *priority),
            ..Session::default()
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
        let place = SessionPlacementRequest {
            desktop_id: given(asked.desktop_id),
            session_id: session.id.clone(),
            kind: PANE_KIND_AGENT.into(),
            runtime_id: uuid::Uuid::new_v4().to_string(),
            anchor_pane_id: given(asked.anchor_pane_id),
            direction: match asked.direction.as_deref() {
                Some(DIRECTION_HORIZONTAL) => DIRECTION_HORIZONTAL.into(),
                _ => DIRECTION_VERTICAL.into(),
            },
            title: label.clone(),
            status: PANE_STATUS_READY.into(),
            focus: true,
            ..SessionPlacementRequest::default()
        };
        Ok(SpawnRequest {
            session,
            label,
            launch: LaunchRequest {
                spawn: SpawnSessionMessage {
                    profile_id,
                    ..m.clone()
                },
                policy: LaunchPolicy { user_started: true },
                worktree: None,
            },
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
        let _lease = self.lock_session_lifecycle(id).await;
        if self.store.session(id).await.is_some() {
            return Err(format!(
                "persist the launch of session {id}: session {id} is open already"
            ));
        }
        let run = self.sessions.lifecycles().begin_launch(self.life.ctx(), id);
        let run = run.map_err(|err| err.to_string())?;
        let placed = self.launch_new_session(&run.ctx, client, &request).await;
        drop(run);
        self.settle_launch_phase_after_run(id).await;
        placed
    }

    async fn launch_new_session(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        client: &Arc<WsClient>,
        request: &SpawnRequest,
    ) -> Result<Placed, String> {
        let id = &request.session.id;
        let placed = self.begin_launch(client, request).await?;
        let mut step = launch_step("running");
        step.started_at = Some(golang::rfc3339_nano(self.clock.wall()));
        self.mark_launch_step(id, 0, step.clone()).await;
        if let Err(err) = self.run_launch(ctx, request).await {
            if !self.sessions.lifecycles().launch_closing(id) {
                self.fail_launch_step(id, 0, step, &err).await;
            }
            return Err(err);
        }
        Ok(placed)
    }

    async fn begin_launch(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        request: &SpawnRequest,
    ) -> Result<Placed, String> {
        let session = &request.session;
        let failed = |err: String| format!("persist the launch of session {}: {err}", session.id);
        let launch = SessionLaunch {
            request: golang::json(&request.launch).map_err(|err| failed(err.to_string()))?,
            steps: vec![launch_step("pending")],
        };
        self.store
            .add_with_launch_unless_teardown(session.clone(), &request.label, launch, Vec::new())
            .await
            .map_err(|err| failed(err.to_string()))?;
        pausepoint::at(pausepoints::LAUNCH_SESSION_STORED).await;
        let placed = self
            .holding_arrangements(client, self.place_announcing(client, request))
            .await;
        if placed.is_err() {
            self.discard_spawn_session(&session.id).await;
        }
        placed
    }

    async fn place_announcing(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        request: &SpawnRequest,
    ) -> Result<Placed, String> {
        let (session, place) = (&request.session, &request.place);
        let placing = self.store.place_launched_session(place.clone());
        let (desktop, pane_id) = placing.await.map_err(|err| {
            let failed = format!(
                "cannot place session {} in profile {}: placing it on desktop {} beside pane {} failed: {err}",
                session.id,
                session.profile_id,
                golang::quote(&place.desktop_id),
                golang::quote(&place.anchor_pane_id),
            );
            self.logf(&failed);
            failed
        })?;
        self.publish_fact(SESSION_REGISTERED, &session.id).await;
        self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, &desktop.profile_id)
            .await;
        self.send_arrangement(client, &session.id).await;
        Ok(Placed {
            desktop_id: desktop.id,
            pane_id,
        })
    }

    pub async fn fail_launch_step(&self, id: &str, index: usize, mut step: LaunchStep, err: &str) {
        step.state = "failed".into();
        step.error = Some(err.into());
        step.finished_at = Some(golang::rfc3339_nano(self.clock.wall()));
        self.mark_launch_step(id, index, step).await;
    }

    async fn mark_launch_step(&self, id: &str, index: usize, step: LaunchStep) {
        match self
            .store
            .set_launch_step(
                id,
                index as i64,
                step,
                vec![Event::new(SESSION_LAUNCH_CHANGED, id)],
            )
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
        let (session, terminal) = (&request.session, &request.place.runtime_id);
        let id = &session.id;
        self.start_on_machine(ctx, session, terminal, request.cols, request.rows)
            .await?;
        self.end_launch(id).await;
        self.record_recent_location(session).await;
        self.publish_fact(SESSION_TERMINAL_BUILD_CHANGED, id).await;
        Ok(())
    }

    pub async fn end_launch(&self, id: &str) {
        match self
            .store
            .remove_session_launch(id, vec![Event::new(SESSION_LAUNCH_CHANGED, id)])
            .await
        {
            Ok(true) => {
                self.mark_session_live(id);
                self.announce_committed().await
            }
            Ok(false) => {}
            Err(err) => self.logf(&format!("launch of {id}: {err}")),
        }
    }

    async fn record_recent_location(&self, session: &Session) {
        let (profile, here) = (&session.profile_id, self.store.machine_id());
        self.store
            .upsert_recent_location(profile, here, &session.directory, "")
            .await;
    }

    /// The settings that Go adds to it are not converted.
    async fn keep_launch_intent(&self, id: &str) -> Result<(), String> {
        if self.store.launch_intent(id).await.is_some() {
            return Ok(());
        }
        let intent = LaunchIntent {
            approval_route: "user".into(),
            asks: true,
            ..LaunchIntent::default()
        };
        self.store
            .set_launch_intent(id, intent)
            .await
            .map_err(|err| format!("persist terminal launch intent: {err}"))
    }

    async fn run_env(&self, lifecycle: &str) -> Vec<String> {
        let lifecycle = lifecycle.to_string();
        files::run(move |fs| run_env(fs, &lifecycle)).await
    }

    async fn start_on_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &Session,
        terminal: &str,
        cols: u16,
        rows: u16,
    ) -> Result<(), String> {
        let (id, started_at) = (&session.id, self.clock.wall());
        self.keep_launch_intent(id).await?;
        self.store.set_session_launched_at(id, started_at).await;
        pausepoint::at(pausepoints::TERMINAL_STARTING).await;
        if let Some(err) = ctx.err() {
            return Err(err.to_string());
        }
        let login_shell_env = self.launch_env(ctx).await?;
        self.restart_session_monitor(id, terminal, &session.directory)
            .await;
        if self.terminals.showing(terminal).is_none() {
            self.terminals.expect(terminal, id, false);
        }
        pausepoint::at(pausepoints::AGENT_LAUNCH_ACTIVATING).await;
        let lifecycle_id = uuid::Uuid::new_v4().to_string();
        let options = SpawnOptions {
            id: terminal.into(),
            cwd: session.directory.clone(),
            agent: "shell".into(),
            cols,
            rows,
            theme: self.terminals.theme(),
            daemon_env: self.run_env(&lifecycle_id).await,
            lifecycle_id,
            login_shell_env,
            ..SpawnOptions::default()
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
        let cleared = self
            .store
            .delete_session_exit_screen_before(id, started_at)
            .await;
        if let Err(err) = cleared {
            self.logf(&format!(
                "exit screen of the previous process not cleared: session={id} err={err}"
            ));
        }
        self.announce_committed().await;
        if let Some(monitor) = self.monitors.of(id) {
            monitor.refresh().await;
        }
        Ok(())
    }

    async fn commit_started_terminal(&self, ctx: &CancelCtx, id: &str) -> Result<(), String> {
        if let Some(err) = ctx.err() {
            return Err(err.to_string());
        }
        let _monitor = self.monitors.lock_state(id.to_string()).await;
        match self.save_session_runtime(id, "idle", true, None).await {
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
        let _lease = self.lock_session_lifecycle(&id).await;
        let session = self
            .store
            .session(&id)
            .await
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
        self.ensure_lifecycle_seeded(&id).await;
        self.sessions
            .lifecycles()
            .observe_runtime_phase(&id, SessionPhase::Recoverable);
        let run = self
            .sessions
            .lifecycles()
            .begin_launch(self.life.ctx(), &id);
        let run = run.map_err(|err| err.to_string())?;
        let started = self.start_on_machine(&run.ctx, &session, terminal, cols, rows);
        let started = started.await;
        if started.is_ok() {
            self.mark_session_live(&id);
        }
        drop(run);
        self.settle_launch_phase_after_run(&id).await;
        started?;
        self.publish_fact_with(SESSION_RESPAWNED, &id, &json!({"terminal": terminal}))
            .await;
        self.record_recent_location(&session).await;
        Ok(())
    }
}

impl Daemon {
    async fn allow_spawn(&self, selected: &str, m: &SpawnSessionMessage) -> Result<(), Denied> {
        self.require_client_profile(selected, &m.profile_id).await?;
        self.require_session_in_profile(selected, m.spawned_from.as_deref().unwrap_or_default())
            .await?;
        match m
            .placement
            .as_ref()
            .and_then(|placement| placement.desktop_id.as_deref())
        {
            Some(desktop) => self.require_desktop_in_profile(selected, desktop).await,
            None => Ok(()),
        }
    }

    fn refuse_spawn(&self, client: &Arc<WsClient>, m: &SpawnSessionMessage, refusal: &Refusal) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, "spawn_session", refusal.reason())
            }
            Refusal::Denied(denied) => {
                self.send_to_client(client, &json!({"event": "spawn_result", "id": m.id, "success": false, "error": denied.reason}));
            }
        }
    }
}
