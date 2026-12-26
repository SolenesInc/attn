//! The part of an agent's launch that runs on its machine, and what the home sends for it.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::setting;
use attn_git::checkout::Ready;
use attn_git::foldertrust::{self, Worked};
use attn_harness::Error;
use attn_harness::harness::{
    self, ConversationRef, Kind, LaunchOptions, LaunchRequest, Lifetime, Reason, Recovery, RunEnd,
    RunEndReason, StateAuthority, TerminalEvent, TitleKind, TurnStarts,
};
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResult, AgentCatalogResultMessage, ChatPermissionMode,
    ConversationReadinessMessage, ConversationReadinessResult, LaunchCommittedMessage, Session,
};
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, From, PartError, Recovery as WhileRecovering, Rules, own_view};
use attn_rt::{CancelCtx, pausepoint};
use attn_schema::sqlite::hostname;
use attn_session_monitor::{self as monitor, ConversationProposal, Evidence, Monitor};
use attn_terminals::ptybackend::SpawnOptions;
use attn_transcript::prompts::Launch;
use serde::{Deserialize, Serialize};

use super::runtime_facts::moment;
use crate::daemon::{Daemon, Features, Nothing};
use crate::monitor::with_seed;
use crate::pausepoints;
use crate::plugins::harness_models::ModelScope;
use crate::repositories::git_executor::{GitTask, GitTaskKind};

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

/// What an agent's machine needs of its home to start the agent.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AgentLaunch {
    pub context: Launch,
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub awareness_dirs: Vec<String>,
    pub initial_prompt: String,
    #[serde(with = "harness::named_lifetime")]
    pub lifetime: Option<Lifetime>,
    #[serde(with = "harness::named_lifetime")]
    pub previous_lifetime: Option<Lifetime>,
    pub profile: String,
    pub owner: String,
    #[serde(with = "named_kind")]
    pub kind: Kind,
    /// What the home knows of the session, for a machine that has not run it before.
    pub monitor: monitor::Launch,
    pub install_workflow_skill: bool,
    pub require_workflow_skill: bool,
    pub install_attn_stack: bool,
    pub added_terminal: bool,
    pub fresh_cost: bool,
    #[serde(with = "moment")]
    pub started_at: Option<SystemTime>,
    pub worked_folders: Worked,
    pub keeps_failed_start: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub permission_mode: ChatPermissionMode,
}

mod named_kind {
    use attn_harness::harness::Kind;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(kind: &Kind, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(kind.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Kind, D::Error> {
        Ok(Kind::read(&String::deserialize(from)?).unwrap_or_default())
    }
}

impl AgentLaunch {
    fn prompted(&self) -> bool {
        !self.initial_prompt.trim().is_empty()
    }

    /// The run that the launch ends with, empty when the harness's server runs the session.
    pub fn run_of(launch: Option<&AgentLaunch>, options: &SpawnOptions) -> String {
        match launch {
            Some(launch) if launch.lifetime != Some(Lifetime::InServer) => {
                options.lifecycle_id.clone()
            }
            _ => String::new(),
        }
    }
}

pub fn decode_agent_launch(raw: Option<&str>) -> Result<Option<AgentLaunch>, Error> {
    let launch = raw.map(serde_json::from_str).transpose();
    launch.map_err(|err| format!("decode agent launch: {err}").into())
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
        terminal: options.id.clone(),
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
        note: serde_json::from_str(launch.monitor.run_record.note.trim()).unwrap_or_default(),
        lifecycle: options.lifecycle_id.clone(),
        owner: launch.owner.clone(),
        keeps_failed_start: launch.keeps_failed_start,
        ..LaunchRequest::new(reason, session)
    }
}

pub fn reviewer_in_loop(options: &SpawnOptions) -> bool {
    ApprovalRoute::read(&options.approval_route).is_some_and(ApprovalRoute::reviewer_in_loop)
}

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
            .prepare_launch_context(session, self_report, tools, "")
            .await?;
        Ok(AgentLaunch {
            context: prepared.launch,
            awareness_dirs: prepared.awareness_dirs,
            owner: self.harnesses().harness_of(agent).owner,
            kind,
            ..AgentLaunch::default()
        })
    }

    pub async fn worked_folders(&self, profile: &str) -> Worked {
        Worked {
            directories: self.store.started_conversation_directories(profile).await,
            origins: self.store.started_repository_origins(profile).await,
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
        let kind = Kind::read(&session.kind).unwrap_or_default();
        let signals = self.signals_of(&options.agent, kind);
        fresh.conversation.initial_prompt_owed = launch.prompted()
            && (signals.turn_starts == TurnStarts::Reported
                || signals.state_authority == StateAuthority::ByHarness);
        let known = match self.store.has_session_runtime(&session.id).await {
            true => self.monitor_launch(&session.id).await,
            false => launch.monitor.clone(),
        };
        let seed = with_seed(known, session);
        let Some(monitor) = self.start_session_monitor(&session.id).await else {
            return;
        };
        let lifetime = launch.lifetime.unwrap_or(Lifetime::InTerminal);
        if self.owned_by_server(&options.agent, &session.kind, lifetime)
            && !options.resume_session_id.is_empty()
        {
            let view = self.session_runtime_view(&session.id).await;
            if view.is_some_and(|view| view.state.state == STATE_RECOVERABLE) {
                monitor.begin(seed).await;
            }
            monitor.record_reviewer(reviewer_in_loop(options)).await;
            monitor.remember_initial_prompt(&launch.initial_prompt);
            return;
        }
        if !options.resume_session_id.is_empty() {
            fresh.conversation.last_classifier = monitor.standing_verdict();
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
                session: session.into(),
                prompted: launch.prompted(),
            };
            let terminal = self.primary_terminal(session).await;
            self.terminal_event(&terminal, started).await;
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
        let terminal = &*m.terminal_id;
        let session = self.terminals.showing(terminal);
        if !m.committed {
            match session {
                Some(session) => self.abort_machine_agent(&session, terminal).await,
                None => self.terminal_event(terminal, TerminalEvent::Dropped).await,
            }
            let (d, profile) = (self.clone(), m.profile_id.clone());
            self.life.go("releaseLinksAfterLaunchAbort", async move {
                for (_, _, adapter) in d.harnesses().adapters() {
                    adapter.released(&profile).await;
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
            session: session.into(),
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
            terminal_id: terminal.into(),
            committed,
            profile_id: profile.into(),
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
        let kind = Kind::read(&m.kind).unwrap_or_default();
        let adapter = self.adapter(&harness.id, kind)?;
        if adapter.facts().recovery == Recovery::ByServer {
            return answer(true, true);
        }
        let known_lifetimes = [Lifetime::InTerminal, Lifetime::InServer];
        let asked = ConversationRef {
            harness: harness.id,
            profile: m.profile,
            id: m.conversation,
            lifetime: known_lifetimes
                .into_iter()
                .find(|known| known.to_string() == m.lifetime),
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
            kind: kind.as_str().into(),
            conversation: conversation.into(),
            restore,
            profile: profile.into(),
            lifetime: self.lifetime(session).await.to_string(),
            ..ConversationReadinessMessage::default()
        };
        self.call(&CancelCtx::background(), asked).await
    }
}

impl Daemon {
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
                profile: m.profile_id.unwrap_or_default(),
                harness,
                kind: kind.unwrap_or_else(|| Kind::Terminal.as_str().into()),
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
        m.profile_id = own.then_some(profile);
        let mut result = AgentCatalogResultMessage {
            request_id: m.request_id.clone(),
            host: m.host.clone(),
            ..AgentCatalogResultMessage::new()
        };
        match self.call(&CancelCtx::background(), m).await {
            Ok(catalog) => {
                result.catalog = Some(catalog);
                result.success = true;
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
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
                    .is_some_and(|adapter| adapter.installation != "missing");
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::Value;

    use super::*;

    #[test]
    fn a_launch_crosses_between_the_go_and_the_rust_daemon() {
        let launches: HashMap<String, Value> =
            serde_json::from_str(include_str!("../../testdata/agent_launch.json")).unwrap();
        let read = |name: &str| {
            let launch = decode_agent_launch(Some(&launches[name].to_string()));
            launch.unwrap().unwrap()
        };
        assert_eq!(
            serde_json::to_value(read("full")).unwrap(),
            launches["full"]
        );
        let empty = read("empty");
        assert_eq!(
            serde_json::to_value(&empty).unwrap(),
            serde_json::to_value(AgentLaunch::default()).unwrap()
        );
        assert!(empty.awareness_dirs.is_empty() && !empty.monitor.known);
    }
}
