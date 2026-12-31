//! Starts a session's agent again in the terminal that shows it.

use std::sync::Arc;

use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::launchmodel::{LaunchModel, ModelChoice};
use attn_git::worktree_maintenance::CleanupProtection;
use attn_harness::Error;
use attn_harness::harness::{Kind, LaunchRequest, Lifetime, Reason};
use attn_protocol::{
    Command, ReloadSessionMessage, ReloadSessionResultMessage, Session, TerminalLaunchMessage,
    TerminalLaunchResult, TerminalRestartMessage,
};
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;
use attn_rt::receive::{From, Holds, Recovery, Refusal, Rules, within_profile};
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::agent_launch::AgentLaunch;
use attn_session_monitor::session_lifecycle::SessionPhase;
use attn_terminals::ptybackend::{SessionLaunchParams, SpawnOptions};

use crate::approval_route::{apply_approval_route, launch_intent_of, recorded_approval_route};
use crate::launch::Again;
use crate::prelude::*;
use crate::session_lifetime::is_chat;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_base::sessions::launch::stored_intent_spawn;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_base::sessions::session_profile::LaunchCompletion;
use attnd_base::sessions::spawn_pipeline::deref;
use attnd_base::terminals::terminal_start::with_lifecycle_id;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const SHELL: &str = "shell";

const NOT_FOUND: &str = "session not found";

const DEFAULT_COLS: u16 = 80;

const DEFAULT_ROWS: u16 = 24;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::reload_session_of_app,
        Holds,
        within_profile(|d: &Daemon, profile, m: &ReloadSessionMessage| {
            Box::pin(d.require_session_in_profile(profile, m.id.as_str()))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_reload),
            ..Rules::default()
        },
    );
}

fn refuse_phase(phase: SessionPhase) -> Result<(), Error> {
    match phase {
        SessionPhase::Closing => Err("session is closing".into()),
        SessionPhase::Launching => Err("session is launching".into()),
        SessionPhase::Closed => Err(NOT_FOUND.into()),
        _ => Ok(()),
    }
}

/// What the host of a Claude session wrote before it wrote its executable for every harness.
fn recorded_legacy_executable(agent: &str, params: &SessionLaunchParams) -> String {
    match agent {
        "claude" => params.claude_executable.clone(),
        _ => String::new(),
    }
}

#[methods]
impl Daemon {
    /// The client goes on meanwhile. What it asks of a terminal on an outpost waits for the reload.
    async fn reload_session_of_app(self: Arc<Self>, from: From<Self>, m: ReloadSessionMessage) {
        let (d, client, id) = (self.clone(), from.client.clone(), m.id.clone());
        let work = async move {
            let reloaded = d.reload_session(m.id.as_str(), m.cols, m.rows).await;
            let refused = reloaded.err().map(|err| err.to_string());
            d.answer_reload(&client, &m, refused.as_deref());
        };
        if self.session_host(id.as_str()).await.is_empty() {
            self.life.go(ReloadSessionMessage::CMD, work);
        } else {
            self.beside_in_order_of(&from.client, id.as_str(), work)
                .await;
        }
    }

    fn answer_reload(
        &self,
        client: &Arc<WsClient>,
        m: &ReloadSessionMessage,
        refused: Option<&str>,
    ) {
        let answer = ReloadSessionResultMessage {
            success: refused.is_none(),
            id: m.id.clone(),
            error: refused.map(str::to_string),
            ..ReloadSessionResultMessage::new()
        };
        self.send_to_client(client, &answer);
        self.answer_command(client, m.request_id.as_deref(), refused.map_or(Ok(()), Err));
    }

    fn refuse_reload(&self, client: &Arc<WsClient>, m: &ReloadSessionMessage, refusal: &Refusal) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, ReloadSessionMessage::CMD, refusal.reason())
            }
            Refusal::Denied(denied) => self.answer_reload(client, m, Some(&denied.reason)),
        }
    }

    pub async fn reload_session(
        self: &Arc<Self>,
        id: &str,
        cols: i64,
        rows: i64,
    ) -> Result<(), Error> {
        let id = id.trim();
        if id.is_empty() {
            return Err(NOT_FOUND.into());
        }
        if let Some(session) = self
            .store
            .across_profiles("check host of session being reloaded")
            .session(id)
            .await
            && deref(&session.host).is_empty()
        {
            self.await_harness(&CancelCtx::background(), &session.agent)
                .await;
        }
        let live = {
            let _lease = self.lock_session_lifecycle(id).await;
            self.reload_live_session(id).await?
        };
        let completion = match live {
            Some(completion) => completion,
            None => {
                self.resume_as_member(
                    &attn_protocol::SessionID::new(id),
                    Box::pin(async {
                        match self.reload_session_from_intent(id, cols, rows).await? {
                            Again::Placed(completion) => Ok(completion),
                            Again::Command(message, policy) => {
                                self.retry_outpost_command(*message, *policy).await?;
                                Ok(None)
                            }
                        }
                    }),
                )
                .await?
            }
        };
        self.complete_launch(completion.as_ref()).await;
        Ok(())
    }

    /// Starts a live session's agent again, so that it reads what it is launched with anew. One that cannot be started that
    /// way keeps its agent.
    pub async fn reload_session_agent(self: &Arc<Self>, id: &str) {
        let id = id.trim();
        let completion = {
            let _lease = self.lock_session_lifecycle(id).await;
            let phase = self.session_phase(id).await;
            if phase != SessionPhase::Live {
                return self.logf(&format!("reload: session {id} is {phase}; skipping"));
            }
            let session = self
                .store
                .across_profiles("load live session for agent reload")
                .session(id)
                .await;
            let Some(session) = session.filter(|session| !is_chat(session)) else {
                return;
            };
            let agent = &session.agent;
            if !self.agent_supports_chief_reload(agent, self.kind_of(id).await) {
                return self.logf(&format!(
                    "reload: agent {} for session {id} has no chief-guidance launch path; skipping",
                    quote(agent)
                ));
            }
            let options = match self.reload_options(&session).await {
                Ok(options) => options,
                Err(err) => {
                    return self.logf(&format!(
                        "reload: cannot reconstruct launch params for {id}: {err}; aborting (live worker preserved)"
                    ));
                }
            };
            let reloaded = self.execute_reload(&session, options).await;
            pausepoint::at(pausepoints::SESSION_AGENT_RELOAD_ATTEMPTED).await;
            match reloaded {
                Ok(completion) => completion,
                Err(err) => return self.logf(&format!("reload: {err}")),
            }
        };
        self.complete_launch(completion.as_ref()).await;
    }

    fn agent_supports_chief_reload(&self, agent: &str, kind: Kind) -> bool {
        let options = self.facts_or_none(agent, kind).options;
        options.launch_instructions && options.resume
    }

    /// None when no terminal of the session runs. The caller holds the session's lease.
    async fn reload_live_session(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<Option<Option<LaunchCompletion>>, Error> {
        self.require_live_session_host(id).await?;
        let phase = self.session_phase(id).await;
        refuse_phase(phase)?;
        if phase != SessionPhase::Live {
            return Ok(None);
        }
        let session = self
            .store
            .across_profiles("load live session to reload")
            .session(id)
            .await
            .ok_or(NOT_FOUND)?;
        if is_chat(&session) {
            return Ok(None);
        }
        let options = self.reload_options(&session).await?;
        self.execute_reload(&session, options).await.map(Some)
    }

    async fn reload_session_from_intent(
        self: &Arc<Self>,
        id: &str,
        cols: i64,
        rows: i64,
    ) -> Result<Again<Option<LaunchCompletion>>, Error> {
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance
            .protect_from_automatic_cleanup(self.life.ctx())
            .await;
        let _lease = self.lock_session_lifecycle(id).await;
        if let Some(reloaded) = self.reload_live_session(id).await? {
            return Ok(Again::Placed(reloaded));
        }
        let session = self
            .store
            .across_profiles("load session to reload from stored intent")
            .session(id)
            .await
            .ok_or(NOT_FOUND)?;
        if !is_chat(&session) && (cols <= 0 || rows <= 0) {
            return Err("reload requires pty geometry when no live worker exists".into());
        }
        let intent = self.store.launch_intent(id).await;
        let intent = intent.ok_or("no stored launch intent")?;
        let start = self
            .admit_recorded_start(
                protection.ctx(),
                session.id.as_str(),
                deref(&session.host),
                &session.directory,
            )
            .await?;
        let (mut msg, policy) = stored_intent_spawn(&session, intent, start, cols, rows);
        let owed = self.owed_initial_prompt(id);
        if !owed.is_empty() {
            msg.initial_prompt = Some(owed);
        }
        if policy.command.is_some() {
            return Ok(Again::Command(Box::new(msg), Box::new(policy)));
        }
        let placed = self
            .run_spawn_pipeline_locked(&protection, msg, policy, None)
            .await?;
        Ok(Again::Placed(placed.completion))
    }

    async fn require_live_session_host(self: &Arc<Self>, id: &str) -> Result<(), Error> {
        let host = self.session_host(id).await;
        if !host.is_empty() && self.session_live(id).await {
            self.outpost_conn(&host).await?;
        }
        Ok(())
    }

    pub(super) fn owed_initial_prompt(&self, id: &str) -> String {
        let monitor = self.session_monitor(id);
        monitor
            .map(|monitor| monitor.owed_initial_prompt())
            .unwrap_or_default()
    }

    async fn execute_reload(
        self: &Arc<Self>,
        session: &Session,
        options: SpawnOptions,
    ) -> Result<Option<LaunchCompletion>, Error> {
        let (id, host) = (
            session.id.as_str(),
            self.session_host(session.id.as_str()).await,
        );
        let host_name = match &*host {
            "" => None,
            host => {
                self.outpost_conn(host).await?;
                Some(self.outpost_name(host).await)
            }
        };
        let previous = self.lifetime(id).await;
        let mut options = options;
        let mut started = None;
        if options.agent != SHELL {
            let asked = LaunchRequest {
                terminal: attn_protocol::TerminalID::new(&options.id),
                lifetime: Some(previous),
                conversation: options.resume_session_id.clone(),
                picker: options.resume_picker,
                ..LaunchRequest::new(Reason::Reload, attn_protocol::SessionID::new(id))
            };
            let adapter = self.adapter_of(&options.agent, self.kind_of(id).await);
            let planned = adapter.plan(&asked)?;
            options = with_lifecycle_id(options);
            let agent = self
                .agent_reload_launch(session, &options, planned.lifetime)
                .await?;
            started = Some((planned, agent));
        }
        let agent = started.as_ref().map(|(_, agent)| agent);
        let restart = TerminalRestartMessage {
            host_name,
            session_id: session.id.clone(),
            terminal_id: attn_protocol::TerminalID::new(&options.id),
            launch: serde_json::to_string(&options)?,
            agent: agent.map(serde_json::to_string).transpose()?,
            ..TerminalRestartMessage::default()
        };
        let running = self.terminal_launch(&options.id).await?;
        let moved = started.as_ref().map(|(planned, _)| planned.lifetime);
        let moved = moved.filter(|lifetime| *lifetime != previous);
        if let Some(lifetime) = moved {
            self.move_session_lifetime(id, lifetime).await;
        }
        let run = running.lifecycle_id.unwrap_or_default();
        let replacing = self.replacing_run(id, &run);
        if let Some((planned, _)) = &started {
            self.record_launch_conversation(id, planned, "reload").await;
        }
        let restarted = self.call::<_, Nothing>(self.life.ctx(), restart).await;
        if let Err(err) = restarted {
            drop(replacing);
            if moved.is_some() {
                self.move_session_lifetime(id, previous).await;
            }
            return Err(err);
        }
        if let Some(replacing) = replacing {
            replacing.replaced();
        }
        self.record_reload(id, &options).await;
        self.announce_reload(id, &options).await;
        Ok(started.map(|(_, agent)| LaunchCompletion {
            run: AgentLaunch::run_of(Some(&agent), &options),
            terminal: options.id,
            profile: agent.profile,
        }))
    }

    async fn terminal_launch(
        self: &Arc<Self>,
        terminal: &str,
    ) -> Result<TerminalLaunchResult, Error> {
        let asked = TerminalLaunchMessage {
            terminal_id: attn_protocol::TerminalID::new(terminal),
            ..TerminalLaunchMessage::default()
        };
        self.call(&CancelCtx::background(), asked).await
    }

    async fn move_session_lifetime(self: &Arc<Self>, id: &str, lifetime: Lifetime) {
        if let Err(err) = self.store.set_session_lifetime(id, lifetime).await {
            return self.logf(&format!("reload: {err}"));
        }
        self.start_session_monitor(id).await;
    }

    async fn announce_reload(&self, id: &str, options: &SpawnOptions) {
        self.publish_ephemeral(EphemeralFact::SessionRespawned {
            session: id.into(),
            terminal: options.id.clone(),
        })
        .await;
        self.logf(&format!(
            "reload: respawned {id} (agent={} resume={} yolo={})",
            options.agent,
            !options.resume_session_id.is_empty(),
            options.yolo_mode
        ));
    }

    async fn record_reload(&self, id: &str, options: &SpawnOptions) {
        let mut intent = launch_intent_of(options);
        intent.asks = self.launched_with_asks(id).await;
        let kind = self.kind_of(id).await;
        intent.agent_tools = self.carries_agent_tools(&options.agent, kind).await;
        self.launch_vent_intent(id).await.apply_to(&mut intent);
        if let Some(prior) = self.store.launch_intent(id).await {
            intent.command = prior.command;
        }
        if let Err(err) = self.store.set_launch_intent(id, intent).await {
            self.logf(&format!("save launch intent: {err}"));
        }
    }

    async fn reload_options(self: &Arc<Self>, session: &Session) -> Result<SpawnOptions, Error> {
        let id = session.id.as_str();
        let terminal = self.primary_terminal(id).await;
        let recorded = self.terminal_launch(terminal.as_str()).await?;
        let unrecorded = if recorded.unrecordable.unwrap_or_default() {
            "backend does not record launch params".to_string()
        } else if !self.terminal_carries_launch(id).await {
            format!("terminal {terminal} runs a link, not session {id}'s own launch")
        } else if let Some(err) = recorded.read_error {
            return Err(err.into());
        } else if let Some(params) = &recorded.params {
            let params: SessionLaunchParams = serde_json::from_str(params)
                .map_err(|err| format!("decode launch params: {err}"))?;
            let params = self.with_intended_route(id, params).await?;
            return self
                .reload_options_from(session, terminal.into_inner(), &recorded, params)
                .await;
        } else {
            deref(&recorded.unrecorded).to_string()
        };
        let Some(intent) = self.store.launch_intent(id).await else {
            return Err(format!("{unrecorded}; no stored launch intent exists either").into());
        };
        self.logf(&format!(
            "reload: using stored launch intent for {id}: {unrecorded}"
        ));
        let params = SessionLaunchParams {
            recorded: true,
            yolo_mode: intent.yolo_mode,
            approval_route: intent.approval_route,
            executable: intent.executable,
            effort: intent.effort,
            unattended_launch: intent.unattended_launch,
            ..SessionLaunchParams::default()
        };
        self.reload_options_from(session, terminal.into_inner(), &recorded, params)
            .await
    }

    async fn with_intended_route(
        &self,
        id: &str,
        params: SessionLaunchParams,
    ) -> Result<SessionLaunchParams, Error> {
        let (route, unattended) = (&params.approval_route, &params.unattended_launch);
        let known = recorded_approval_route(route, params.yolo_mode, unattended)
            .map_err(|err| format!("read launch params: {err}"))?;
        if known.is_some() {
            return Ok(params);
        }
        let intent = self.store.launch_intent(id).await;
        let route = intent.map(|intent| intent.approval_route);
        let route = route.filter(|route| ApprovalRoute::read(route).is_some());
        Ok(SessionLaunchParams {
            approval_route: route.unwrap_or_else(|| params.approval_route.clone()),
            ..params
        })
    }

    async fn reload_options_from(
        self: &Arc<Self>,
        session: &Session,
        terminal: String,
        recorded: &TerminalLaunchResult,
        mut params: SessionLaunchParams,
    ) -> Result<SpawnOptions, Error> {
        let id = session.id.as_str();
        let agent = match session.agent.trim() {
            "" => return Err(format!("session {id} names no harness to reload").into()),
            agent if equal_fold(agent, SHELL) => SHELL.to_string(),
            _ => {
                let harness = self.harnesses().find(&session.agent);
                let harness = harness
                    .map_err(|_| format!("agent {} is not available", quote(&session.agent)))?;
                harness.id
            }
        };
        let conversation = self.reload_conversation(session, &agent).await?;
        let intent = self.store.launch_intent(id).await;
        match &intent {
            Some(intent) => {
                params.executable.clone_from(&intent.executable);
                params.model = intent.launched_model();
                if !params.unattended_launch.is_zero() {
                    params.unattended_launch.model = params.model.id().into();
                }
            }
            None if params.executable.is_empty() => {
                params.executable = recorded_legacy_executable(&agent, &params);
            }
            None => {}
        }
        let mut options = SpawnOptions {
            id: terminal,
            cwd: session.directory.as_unverified_str().into(),
            label: session.label.clone(),
            cols: recorded.cols.map_or(DEFAULT_COLS, |cols| cols as u16),
            rows: recorded.rows.map_or(DEFAULT_ROWS, |rows| rows as u16),
            resume_session_id: conversation,
            theme: self.terminals.theme(),
            yolo_mode: params.yolo_mode,
            approval_route: params.approval_route.clone(),
            executable: params.executable,
            model: params.model,
            effort: params.effort,
            context_window_cap: self.launch_context_window_cap(id, &session.agent).await,
            agent,
            ..SpawnOptions::default()
        };
        if let Some(command) = intent.and_then(|intent| intent.command) {
            options.agent_argv = command.argv;
        }
        let mut changed = None;
        if let Some(member) = self.crew_member_for_session(id).await
            && equal_fold(session.agent.trim(), &member.harness())
            && session.kind == *member.session_kind()
        {
            let (agent, kind) = (&session.agent, &session.kind);
            changed = Some(self.crew_start_model(&member, agent, kind));
            options.effort = self
                .crew_start_effort(&member, agent, kind)
                .unwrap_or_default();
        }
        let unattended = &params.unattended_launch;
        if unattended.is_zero() && options.agent != SHELL {
            options.model = self.reloaded_model(session, options.model, changed).await?;
        }
        if !unattended.is_zero() {
            unattended
                .validate()
                .map_err(|err| format!("invalid recorded unattended launch contract: {err}"))?;
            if !equal_fold(&options.agent, &unattended.agent) {
                return Err(format!(
                    "recorded unattended launch agent {} does not match session agent {}",
                    quote(&unattended.agent),
                    quote(&options.agent)
                )
                .into());
            }
            options = SpawnOptions {
                yolo_mode: false,
                executable: String::new(),
                model: LaunchModel::Unknown,
                effort: String::new(),
                unattended_launch: unattended.clone(),
                ..options
            };
        }
        let route = recorded_approval_route(&params.approval_route, params.yolo_mode, unattended)?;
        apply_approval_route(&mut options, route.unwrap_or(ApprovalRoute::User))?;
        Ok(options)
    }

    /// The recorded model, unless the session's crew member now resolves to another one.
    async fn reloaded_model(
        self: &Arc<Self>,
        session: &Session,
        recorded: LaunchModel,
        changed: Option<ModelChoice>,
    ) -> Result<LaunchModel, Error> {
        let target = LaunchTarget {
            host: self.session_host(session.id.as_str()).await,
            profile: session.profile_id.to_string(),
            harness: session.agent.clone(),
            kind: Kind::from_wire(&session.kind).unwrap_or_default(),
        };
        let recorded = ModelChoice::from(recorded.id());
        let effective = match (changed, target.kind) {
            (Some(ModelChoice::Unset), Kind::Terminal) => Some(ModelChoice::from(
                &*self.default_terminal_model(&target.harness),
            )),
            (changed, _) => changed,
        };
        let kept = match &effective {
            None => true,
            Some(chosen) => chosen.named().is_some() && *chosen == recorded,
        };
        match recorded.named().filter(|_| kept) {
            Some(recorded) => Ok(LaunchModel::recorded(recorded)),
            None => {
                let choice = effective.unwrap_or(ModelChoice::Unset);
                self.launch_model(self.life.ctx(), &target, choice).await
            }
        }
    }

    /// Empty when the agent starts with a conversation of its own.
    async fn reload_conversation(
        self: &Arc<Self>,
        session: &Session,
        agent: &str,
    ) -> Result<String, Error> {
        let id = session.id.as_str();
        let conversation = self.resume_target(agent, id, "").await;
        if conversation.is_empty() {
            return Ok(conversation);
        }
        let host = self.session_host(id).await;
        let kind = Kind::from_wire(&session.kind).unwrap_or_default();
        let profile = &session.profile_id;
        let readiness = self
            .placed_conversation_readiness(
                id,
                &host,
                agent,
                kind,
                profile.as_str(),
                &conversation,
                true,
            )
            .await?;
        if readiness.ready {
            return Ok(conversation);
        }
        if readiness.known {
            return Err(format!(
                "conversation {conversation} could not be prepared for resume; check the daemon log"
            )
            .into());
        }
        self.logf(&format!(
            "reload: resume target {conversation} for session {id} is not resumable (no transcript yet); fresh-spawning instead"
        ));
        Ok(String::new())
    }

    async fn agent_reload_launch(
        &self,
        session: &Session,
        options: &SpawnOptions,
        lifetime: Lifetime,
    ) -> Result<AgentLaunch, Error> {
        let (id, profile) = (session.id.as_str(), session.profile_id.as_str());
        let kind = Kind::from_wire(&session.kind).unwrap_or_default();
        let context = self.agent_launch_context(id, &options.agent, kind).await?;
        Ok(AgentLaunch {
            profile: profile.into(),
            lifetime: Some(lifetime),
            monitor: self.monitor_launch(id).await,
            worked_folders: self.worked_folders(profile).await,
            initial_prompt: self.owed_initial_prompt(id),
            ..context
        })
    }
}
