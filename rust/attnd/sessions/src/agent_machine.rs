//! The part of an agent's launch that runs on its machine, and what the home sends for it.

use std::sync::Arc;

use attn_foundation::setting;
use attn_git::checkout::Ready;
use attn_git::foldertrust;
use attn_git::foldertrust::Worked;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_harness::Error;
use attn_harness::harness::Released;
use attn_harness::harness::{
    ConversationRef, Kind, LaunchOptions, LaunchRequest, Lifetime, Reason, Recovery, RunEnd,
    RunEndReason, StateAuthority, TerminalEvent, TitleKind, TurnStarts,
};
use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResult, AgentCatalogResultMessage,
    ConversationReadinessMessage, ConversationReadinessResult, LaunchCommittedMessage, ProfileID,
    Session, SessionKind, SessionState,
};
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, From, PartError, Recovery as WhileRecovering, Rules, own_view};
use attn_rt::{CancelCtx, pausepoint};
use attn_schema::sqlite::hostname;
use attn_session_monitor::agent_launch::AgentLaunch;
use attn_session_monitor::{ConversationProposal, Evidence, Monitor};
use attn_terminals::ptybackend::SpawnOptions;

use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_base::monitor::starts::{merge_launch, with_seed};
use attnd_base::pausepoints;
use attnd_base::sessions::agent_machine::reviewer_in_loop;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::plugins::harness_models::ModelScope;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::agent_catalog_app,
        Beside,
        own_view(),
        WhileRecovering::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::read_agent_catalog);
    f.commands.machine(false, Daemon::commit_agent_launch);
    f.commands
        .machine(false, Daemon::read_conversation_readiness);
}

pub fn launch_request_of(
    session: &str,
    options: &SpawnOptions,
    launch: &AgentLaunch,
    reload: bool,
) -> LaunchRequest {
    let reason = match (reload, launch.fresh_cost) {
        (true, _) => Reason::Reload,
        (false, false) => Reason::Resume,
        (false, true) => Reason::Start,
    };
    LaunchRequest {
        terminal: attn_protocol::TerminalID::new(options.id.clone()),
        lifetime: launch.lifetime,
        profile: launch.profile.clone(),
        dir: options.cwd.clone(),
        label: options.label.clone(),
        cols: options.cols,
        rows: options.rows,
        conversation: options.resume_session_id.clone(),
        picker: options.resume_picker,
        initial_prompt: launch.initial_prompt.clone(),
        options: LaunchOptions {
            yolo: options.yolo_mode,
            auto_approve: options.auto_approve,
            model: options.model.clone(),
            effort: options.effort.clone(),
            context_cap: options.context_window_cap,
            permission_mode: launch.permission_mode.clone(),
        },
        executable: options.executable.clone(),
        unattended: options.unattended_launch.clone(),
        guidance: launch.context.clone(),
        awareness_dirs: launch.awareness_dirs.clone(),
        attn_remembers: launch.attn_remembers,
        note: serde_json::from_str(launch.monitor.record.run_record_extra.note.trim())
            .unwrap_or_default(),
        lifecycle: options.lifecycle_id.clone(),
        owner: launch.owner.clone(),
        keeps_failed_start: launch.keeps_failed_start,
        ..LaunchRequest::new(reason, attn_protocol::SessionID::new(session))
    }
}

#[methods]
impl Daemon {
    pub async fn agent_launch_context(
        &self,
        session: &str,
        agent: &str,
        kind: Kind,
    ) -> Result<AgentLaunch, Error> {
        let self_report = !self.signals_of(agent, kind).reports_tools;
        let tools = self.carries_agent_tools(agent, kind).await;
        let prepared = self
            .prepare_launch_context(session, self_report, tools)
            .await?;
        Ok(AgentLaunch {
            context: prepared.launch,
            awareness_dirs: prepared.awareness_dirs,
            attn_remembers: prepared.attn_remembers,
            owner: self.harnesses().harness_of(agent).owner,
            kind,
            ..AgentLaunch::default()
        })
    }

    pub async fn worked_folders(&self, profile: &str) -> Worked {
        let store = self.store.for_profile(profile);
        Worked {
            directories: store.started_conversation_directories().await,
            origins: store.started_repository_origins().await,
        }
    }

    async fn trusted_roots(&self, profile: &str) -> Vec<String> {
        let mut roots = vec![self.setting(&setting::PROJECTS_DIRECTORY)];
        match self.notebook_root(profile).await {
            Ok(notebook) => roots.push(notebook),
            Err(err) => self.logf(&format!(
                "folder trust: no Notebook root for profile {profile}: {err}"
            )),
        }
        roots
    }

    async fn user_trusts_folder(&self, profile: &str, dir: &str, worked: &Worked) -> bool {
        let origin_of = |repository: String| async move {
            let identity = GitTask::interactive(GitTaskKind::SessionIdentity);
            let git = &self.repositories.git;
            git.repository_origin(identity, &repository).await
        };
        foldertrust::trusts(dir, self.trusted_roots(profile).await, worked, origin_of).await
    }

    /// Asks the harness what to run in the folder, and puts it into the options.
    pub async fn prepare_machine_agent(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        dir: &Ready,
        options: &mut SpawnOptions,
        launch: Option<&AgentLaunch>,
        reload: bool,
    ) -> Result<(), Error> {
        options.cwd = dir.path().into();
        let Some(launch) = launch else {
            return Ok(());
        };
        if launch.install_workflow_skill {
            self.ensure_delegation_workflow_skill(
                &options.agent,
                launch.require_workflow_skill,
                launch.install_attn_stack,
            )
            .await?;
        }
        let trusted_folder = self
            .user_trusts_folder(&launch.profile, dir.path(), &launch.worked_folders)
            .await;
        let request = LaunchRequest {
            trusted_folder,
            ..launch_request_of(session, options, launch, reload)
        };
        let adapter = self.harnesses().adapter_of(&options.agent, launch.kind);
        let prepared = match adapter.launch(ctx, request).await {
            Ok(mut command) if !command.dir.is_empty() => self
                .validate_crew_bound_launch_dir(session, &command.dir)
                .await
                .map(|dir| {
                    command.dir = dir;
                    command
                }),
            launched => launched,
        };
        let command = match prepared {
            Ok(command) => command,
            Err(err) => {
                self.abort_launch(session).await;
                return Err(err);
            }
        };
        options.agent_argv = command.argv;
        options.agent_env = command.env;
        options.external_cwd = command.dir;
        options.agent_login_shell = command.login_shell;
        options.launch_executable = command.executable;
        options.title_signals = command
            .title_signals
            .as_ref()
            .map(TitleKind::to_string)
            .unwrap_or_default();
        Ok(())
    }

    pub async fn seed_agent_monitor(
        self: &Arc<Self>,
        session: &Session,
        options: &SpawnOptions,
        launch: Option<&AgentLaunch>,
    ) {
        let mut fresh = Evidence::default();
        fresh.terminal.reviewer_in_loop = reviewer_in_loop(options);
        let Some(launch) = launch else {
            if let Some(monitor) = self.start_session_monitor_seeded(session, fresh).await {
                monitor.remember_initial_prompt("");
            }
            return;
        };
        if launch.added_terminal {
            return;
        }
        let kind = Kind::from_wire(&session.kind).unwrap_or_default();
        let signals = self.signals_of(&options.agent, kind);
        fresh.conversation.initial_prompt_owed = launch.prompted()
            && (signals.turn_starts == TurnStarts::Reported
                || signals.state_authority == StateAuthority::ByHarness);
        let local = match self.store.has_session_runtime(session.id.as_str()).await {
            true => Some(self.monitor_launch(session.id.as_str()).await),
            false => None,
        };
        let mut merged = merge_launch(launch.monitor.clone(), local);
        if options.resume_session_id.is_empty() {
            merged.record.standing_verdict = None;
        }
        let seed = with_seed(merged, session);
        let Some(monitor) = self
            .start_session_monitor_with_record(session.id.as_str(), seed.clone())
            .await
        else {
            return;
        };
        let lifetime = launch.lifetime.unwrap_or(Lifetime::InTerminal);
        if self.owned_by_server(&options.agent, &session.kind, lifetime)
            && !options.resume_session_id.is_empty()
        {
            let view = self.session_runtime_view(session.id.as_str()).await;
            let in_loop = reviewer_in_loop(options);
            if view.is_some_and(|view| view.record.core.state == SessionState::Recoverable) {
                monitor.begin_with_reviewer(seed, in_loop).await;
            } else {
                monitor.record_reviewer(in_loop).await;
            }
            monitor.remember_initial_prompt(&launch.initial_prompt);
            return;
        }
        monitor.restart(seed, fresh).await;
        monitor.launched(launch.started_at.unwrap_or_else(|| self.clock.wall()));
        monitor.harness_starting(&options.agent).await;
        monitor.remember_initial_prompt(&launch.initial_prompt);
    }

    pub async fn agent_started(self: &Arc<Self>, session: &str, launch: Option<&AgentLaunch>) {
        let Some(launch) = launch.filter(|launch| !launch.added_terminal) else {
            return;
        };
        if let Some(started_at) = launch.started_at {
            self.clear_exit_screen_before(session, started_at).await;
        }
        if let Some(monitor) = self.session_monitor(session) {
            if launch.prompted() {
                monitor
                    .title_from_prompt(&launch.initial_prompt, false)
                    .await;
            }
            if launch.fresh_cost {
                monitor.start_cost().await;
            }
            monitor.start_transcript_watcher("");
            self.observe_queued_conversation(&monitor).await;
        }
        if launch.lifetime == Some(Lifetime::InServer) {
            let started = TerminalEvent::Started {
                session: attn_protocol::SessionID::new(session),
                prompted: launch.prompted(),
            };
            let terminal = self.primary_terminal(session).await;
            self.terminal_event(terminal.as_str(), started).await;
        }
    }

    /// Takes in what the agent said of its conversation before the store had its session.
    async fn observe_queued_conversation(self: &Arc<Self>, monitor: &Arc<Monitor>) {
        if let Some(queued) = monitor.take_queued_conversation() {
            monitor
                .propose_conversation(queued, ConversationProposal::Observed, "", "")
                .await;
        }
    }

    async fn commit_agent_launch(
        self: Arc<Self>,
        _: CancelCtx,
        m: LaunchCommittedMessage,
    ) -> Result<Nothing, PartError> {
        let terminal = m.terminal_id.as_str();
        let session = self.terminals.showing(terminal);
        if !m.committed {
            match session {
                Some(session) => self.abort_machine_agent(&session, terminal).await,
                None => self.terminal_event(terminal, TerminalEvent::Dropped).await,
            }
            let (d, profile) = (self.clone(), m.profile_id.clone());
            self.life.go("releaseLinksAfterLaunchAbort", async move {
                for (_, _, adapter) in d.harnesses().adapters() {
                    let ended = Released::SessionEnded;
                    adapter.released(profile.as_str(), ended).await;
                }
            });
            self.terminals.unexpect(terminal);
            self.kick_monitor_terminals();
            return Ok(Nothing {});
        }
        let monitor = session.and_then(|session| self.session_monitor(&session));
        if let Some(monitor) = monitor
            && let Some(exit) = monitor
                .finish_launch(m.run_id.as_deref().unwrap_or_default())
                .await
        {
            let d = self.clone();
            self.life.go("handlePTYExitAfterPluginLaunch", async move {
                d.handle_pty_exit(exit).await;
            });
        }
        Ok(Nothing {})
    }

    pub async fn abort_machine_agent(self: &Arc<Self>, session: &str, terminal: &str) {
        if let Some(monitor) = self.session_monitor(session) {
            monitor.forget_initial_prompt();
        }
        self.abort_launch(session).await;
        self.terminal_event(terminal, TerminalEvent::Dropped).await;
    }

    /// Ends the launch that the session's monitor waits for, and tells the harness whose run it was.
    pub async fn abort_launch(self: &Arc<Self>, session: &str) {
        let monitor = self.session_monitor(session);
        let Some((owner, run)) = monitor.and_then(|monitor| monitor.abort_launch()) else {
            return;
        };
        let end = RunEnd {
            session: attn_protocol::SessionID::new(session),
            terminal: self.primary_terminal(session).await,
            owner,
            run,
            reason: RunEndReason::LaunchFailed,
            exit_code: None,
            signal: String::new(),
        };
        self.run_ended(&*self.session_adapter(session).await, end)
            .await;
    }

    /// Tells the terminal's machine whether the home kept what it launched there.
    pub async fn launch_committed(
        self: &Arc<Self>,
        terminal: &str,
        committed: bool,
        profile: &str,
        run: &str,
    ) {
        if committed && !run.is_empty() {
            pausepoint::at(pausepoints::AGENT_LAUNCH_COMMIT_REPORTING).await;
        }
        let told = LaunchCommittedMessage {
            terminal_id: attn_protocol::TerminalID::new(terminal),
            committed,
            profile_id: ProfileID::new(profile),
            run_id: (!run.is_empty()).then(|| run.into()),
            ..LaunchCommittedMessage::default()
        };
        let ctx = CancelCtx::background();
        if let Err(err) = self.call::<_, Nothing>(&ctx, told).await {
            self.logf(&format!(
                "launch_committed: terminal={terminal} committed={committed}: {err}"
            ));
        }
    }

    async fn read_conversation_readiness(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ConversationReadinessMessage,
    ) -> Result<ConversationReadinessResult, PartError> {
        let answer = |known, ready| Ok(ConversationReadinessResult { known, ready });
        let harness = self.harnesses().find(&m.agent);
        let harness = harness.map_err(|_| format!("unknown agent {}", quote(&m.agent)))?;
        if m.conversation.is_empty() {
            return answer(false, false);
        }
        let kind = Kind::from_wire(&m.kind).unwrap_or_default();
        let adapter = self.adapter(&harness.id, kind)?;
        if adapter.facts().recovery == Recovery::ByServer {
            return answer(true, true);
        }
        let asked = ConversationRef {
            harness: harness.id,
            profile: m.profile.into_inner(),
            id: m.conversation,
            lifetime: match m.lifetime {
                attn_protocol::ConversationLifetime::Terminal => Some(Lifetime::InTerminal),
                attn_protocol::ConversationLifetime::Server => Some(Lifetime::InServer),
                attn_protocol::ConversationLifetime::Unrecognized(_) => None,
            },
            ..ConversationRef::default()
        };
        let conversations = adapter.conversations();
        let known = async || {
            let checked = conversations
                .check(&ctx, std::slice::from_ref(&asked))
                .await;
            checked.get(&asked).is_some_and(|found| found.resumable)
        };
        if !m.restore {
            return answer(known().await, false);
        }
        if conversations.prepare(&ctx, &asked).await? {
            return answer(true, true);
        }
        pausepoint::at(pausepoints::CONVERSATION_READINESS_PROBED).await;
        if !known().await {
            return answer(false, false);
        }
        answer(true, conversations.prepare(&ctx, &asked).await?)
    }

    /// Whether the machine that the session starts on can resume the conversation.
    #[expect(
        clippy::too_many_arguments,
        reason = "each names one part of the conversation"
    )]
    pub async fn placed_conversation_readiness(
        self: &Arc<Self>,
        session: &str,
        host: &str,
        agent: &str,
        kind: Kind,
        profile: &str,
        conversation: &str,
        restore: bool,
    ) -> Result<ConversationReadinessResult, PartError> {
        let asked = ConversationReadinessMessage {
            host: host.into(),
            agent: agent.into(),
            kind: kind.to_wire(),
            conversation: conversation.into(),
            restore,
            profile: ProfileID::new(profile),
            lifetime: attn_protocol::ConversationLifetime::from_wire(
                self.lifetime(session).await.to_string(),
            ),
            ..ConversationReadinessMessage::default()
        };
        self.call(&CancelCtx::background(), asked).await
    }

    async fn read_agent_catalog(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: AgentCatalogMessage,
    ) -> Result<AgentCatalogResult, PartError> {
        let mut result = AgentCatalogResult {
            machine: hostname(),
            harnesses: self.delegation_harnesses().await,
            ..AgentCatalogResult::default()
        };
        if let Some(harness) = m.models_for.filter(|harness| !harness.is_empty()) {
            let kind = m.models_kind.filter(|kind| !kind.is_empty());
            let scope = ModelScope {
                profile: m.profile_id.unwrap_or_default().into_inner(),
                harness,
                kind: kind
                    .as_ref()
                    .map(SessionKind::as_str)
                    .unwrap_or(Kind::Terminal.as_str())
                    .to_owned(),
            };
            let refresh = m.refresh_models.unwrap_or_default();
            let catalog = self.models_of_harness(&ctx, &scope, refresh).await?;
            result.models = Some(catalog.models).filter(|models| !models.is_empty());
        }
        Ok(result)
    }

    async fn agent_catalog_app(self: Arc<Self>, from: From<Self>, mut m: AgentCatalogMessage) {
        let profile = from.client.selected_profile();
        let own = !profile.is_empty() && !m.machine_models.unwrap_or_default();
        m.profile_id = own.then_some(ProfileID::new(profile));
        let mut result = AgentCatalogResultMessage {
            request_id: m.request_id.clone(),
            host: m.host.clone(),
            ..AgentCatalogResultMessage::new()
        };
        let renew = m.renew_models.take() == Some(true) && m.models_for.is_some();
        if renew {
            m.refresh_models = None;
        }
        match self.call(&CancelCtx::background(), m.clone()).await {
            Ok(catalog) => {
                result.catalog = Some(catalog);
                result.success = true;
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
        if renew {
            self.renew_agent_models(m);
        }
    }

    /// Refreshes the stored model list for one harness on a machine and announces the result.
    pub fn renew_agent_models(self: &Arc<Self>, mut m: AgentCatalogMessage) {
        let Some(harness) = m.models_for.clone().filter(|harness| !harness.is_empty()) else {
            return;
        };
        let kind = m
            .models_kind
            .as_ref()
            .map(SessionKind::as_str)
            .unwrap_or(Kind::Terminal.as_str())
            .to_owned();
        m.renew_models = None;
        m.refresh_models = Some(true);
        let d = self.clone();
        self.life.go("renew machine models", async move {
            let renewed: Result<AgentCatalogResult, _> = d.call(d.life.ctx(), m).await;
            match renewed {
                Ok(_) => d.tell_models_changed(&harness, &kind).await,
                Err(why) => d.logf(&format!("renew {harness} models: {why}")),
            }
        });
    }

    /// Asks the session's machine whether it can start the agent. One that it does not list may still go on with a
    /// conversation.
    pub async fn require_catalog_agent(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        agent: &str,
        kind: Kind,
        explicit: &str,
        starts_new: bool,
    ) -> Result<(), Error> {
        let asked = AgentCatalogMessage {
            host: host.into(),
            ..AgentCatalogMessage::default()
        };
        let catalog: AgentCatalogResult = self.call(ctx, asked).await?;
        let mut harnesses = catalog.harnesses.iter();
        let starts = match harnesses.find(|harness| harness.id == agent) {
            Some(listed) => {
                let adapter = match kind {
                    Kind::Terminal => &listed.terminal,
                    Kind::Chat => &listed.chat,
                };
                let available = adapter
                    .as_ref()
                    .is_some_and(attn_protocol::HarnessAdapter::available);
                available || !explicit.is_empty()
            }
            None => !starts_new,
        };
        match starts {
            true => Ok(()),
            false => {
                let agent = quote(agent);
                Err(format!("agent {agent} is not available on {}", catalog.machine).into())
            }
        }
    }
}
