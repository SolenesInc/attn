use std::collections::HashSet;
use std::future::ready;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, SystemTime};

use attn_adapters::builtinfacts;
use attn_foundation::command;
use attn_foundation::command::Refusal;
use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::launchenv::merge_environment;
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_git::checkout;
use attn_harness::Error;
use attn_harness::chat_commands::ModelEfforts;
use attn_harness::harness::{
    AgentTools, BinaryRun, BotTold, CallerEnv, ClientCommand, CronJob, EnqueueNow, Events,
    Executable, Exited, FileConversations, Health, Host, HostApprovalRules, HostNotifications,
    HostProfiles, HostSessions, HostTerminals, ID, Kind, Lifetime, McpServer, NamedProfile,
    Notification, OneShot, OneShotFailure, OneShotRequest, OneShotResult, ProfileSnapshot,
    ServerRecords, SessionEvidence, SessionID, SessionLaunchInfo, ShellRun, ShellTile,
    SnapshotChanged, SocketCommand, StoredConversation, TerminalID, TerminalInfo, TerminalSpec,
    TerminalView, Turn, caller_env_keys, environ,
};
use attn_harness::headless::Task;
use attn_harness::sessionstate::{Claim, Source};
use attn_machine::jobs::{CRON_KEY, EnqueueOptions};
use attn_protocol::{
    ApprovalRule, ApprovalRulesKeepMessage, ApprovalRulesKeepResult, BackgroundTask,
    CodexMachineMessage, Response, Session, StopMessage,
};
use attn_rt::bus::Event;
use attn_rt::socket::listen_atomically;
use attn_rt::{CancelCtx, Clock, Lifetime as Life};
use attn_session_monitor::Origin;
use attn_store::{NotificationAction, NotificationRecord, normalize_notification_severity};
use attn_terminals::pty;
use attn_terminals::ptybackend::SpawnOptions;
use futures_util::future::BoxFuture;
use tokio::net::UnixListener;

use crate::monitor::headless::HeadlessCall;
use crate::prelude::*;
use crate::sessions::harness_events::HarnessEvents;
use attnd_base::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ};
use attnd_base::sessions::adapter_terminals::AdapterTerminal;
use attnd_base::sessions::app_server_host::{of_terminal, run_binary};
use attnd_state::daemon::Daemon;
use attnd_state::plugins::harness_models::ModelScope;
use attnd_state::sessions::app_server_host::{HarnessCron, Registered};

/// What each host of one daemon shares.
#[derive(Clone)]
pub struct HostParts {
    pub daemon: Weak<Daemon>,
    pub life: Life,
    pub clock: Clock,
    pub log: Arc<attn_foundation::logging::Logger>,
    pub data_dir: String,
    pub socket: String,
    pub routing_env: Vec<String>,
    pub registered: Arc<Registered>,
}

pub struct AdapterHost {
    pub of: HostParts,
    /// Whose the terminals are that the adapter starts.
    pub owner: String,
    pub events: HarnessEvents,
}

impl AdapterHost {
    pub fn d(&self) -> Arc<Daemon> {
        let daemon = self.of.daemon.upgrade();
        daemon.expect("an adapter runs while its daemon does")
    }
}

impl Host for AdapterHost {
    fn life(&self) -> &Life {
        &self.of.life
    }

    fn clock(&self) -> &Clock {
        &self.of.clock
    }

    fn logf(&self, line: &str) {
        self.of.log.info(line);
    }

    fn events(&self) -> &dyn Events {
        &self.events
    }

    fn sessions(&self) -> &dyn HostSessions {
        self
    }

    fn files(&self) -> &dyn FileConversations {
        self
    }

    fn terminals(&self) -> &dyn HostTerminals {
        self
    }

    fn records(&self) -> &dyn ServerRecords {
        self
    }

    fn notifications(&self) -> &dyn HostNotifications {
        self
    }

    fn profiles(&self) -> &dyn HostProfiles {
        self
    }

    fn approval_rules(&self) -> &dyn HostApprovalRules {
        self
    }

    fn data_dir(&self) -> &str {
        &self.of.data_dir
    }

    fn daemon_socket(&self) -> &str {
        &self.of.socket
    }

    fn spawn_routing_env(&self) -> Vec<String> {
        self.of.routing_env.clone()
    }

    fn plugin_mcp_servers(&self) -> Vec<McpServer> {
        self.d().enabled_plugin_mcp_servers()
    }

    fn setting<'a>(&'a self, setting: &'a Setting) -> BoxFuture<'a, String> {
        Box::pin(ready(self.d().setting(setting)))
    }

    fn secret<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        setting: &'a Setting,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move { self.d().secret(ctx, setting).await })
    }

    fn login_env(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async move { self.d().latest_login_env().await })
    }

    fn server_tools<'a>(&'a self, subject: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(async move { self.d().tools_of_server(subject).await })
    }

    fn terminal_tools<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(async move { self.d().tools_of_terminal(terminal).await })
    }

    fn chat_tools<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(async move { self.d().tools_of_chat(session).await })
    }

    fn executable_health<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        offered: bool,
    ) -> BoxFuture<'a, Health> {
        Box::pin(async move {
            self.d()
                .executable_health(id, kind, executable, offered)
                .await
        })
    }

    fn executable<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        configured: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move {
            let d = self.d();
            let found = d.machine_executable_of(id, kind, executable, configured);
            found.await.map_err(|missing| missing.reason.into())
        })
    }

    fn invalidate_models<'a>(
        &'a self,
        id: &'a str,
        kind: Option<Kind>,
        profile: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.d()
                .harness_models_changed(id, kind.map(Kind::as_str), profile)
                .await
        })
    }

    fn chat_model_name<'a>(
        &'a self,
        chat: &'a str,
        harness: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, String> {
        Box::pin(async move {
            let d = self.d();
            let scope = ModelScope {
                profile: d.session_profile_owner(chat).await,
                harness: harness.into(),
                kind: Kind::Chat.as_str().into(),
            };
            d.known_model_name(&scope, id)
        })
    }

    fn chat_model_efforts(&self, profile: &str, harness: &str, id: &str) -> ModelEfforts {
        let scope = ModelScope {
            profile: profile.into(),
            harness: harness.into(),
            kind: Kind::Chat.as_str().into(),
        };
        self.d().known_model_efforts(&scope, id)
    }

    fn machines(&self) -> BoxFuture<'_, Result<Vec<Machine>, Error>> {
        Box::pin(async move { self.d().machine_names().await })
    }

    fn call_machine<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        message: serde_json::Value,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        Box::pin(async move {
            let message: CodexMachineMessage = serde_json::from_value(message)?;
            self.d().call(ctx, message).await
        })
    }

    fn run_in_shell_tile<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        tile: ShellTile<'a>,
        command: &'a str,
    ) -> BoxFuture<'a, ShellRun> {
        Box::pin(async move {
            let d = self.d();
            let (ran, ended) = match d.open_shell_tile(ctx, tile).await {
                Ok(opened) => {
                    let run = d.run_in_opened_tile(ctx, &opened, tile.label, command);
                    (true, run.await)
                }
                Err(err) => (false, Err(err)),
            };
            ShellRun { ran, ended }
        })
    }

    fn listen_agent_socket<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<UnixListener, Error>> {
        Box::pin(async move { Ok(listen_atomically(path.as_ref()).await?) })
    }

    fn run_binary<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        binary: &'a str,
        args: &'a [&'a str],
        environment: &'a [String],
    ) -> BoxFuture<'a, BinaryRun> {
        Box::pin(async move {
            let login = self.d().login_env.latest(ctx).await;
            if let Some(err) = ctx.err() {
                return BinaryRun {
                    output: Vec::new(),
                    ended: Err(err.into()),
                };
            }
            let base = merge_environment(&environ(), &login);
            run_binary(ctx, binary, args, merge_environment(&base, environment)).await
        })
    }

    fn headless<'a>(
        &'a self,
        task: Task,
        id: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Arc<dyn OneShot>, Error>> {
        Box::pin(async move {
            let call = self.d().headless(task, id, session).await?;
            Ok(Arc::new(CountedOneShot(call)) as Arc<dyn OneShot>)
        })
    }

    fn register_cron(
        &self,
        kind: &str,
        interval: Duration,
        run_on_start: bool,
        job: CronJob,
    ) -> EnqueueNow {
        self.of.registered.crons.lock().push(HarnessCron {
            kind: kind.into(),
            interval,
            run_on_start,
            run: job,
        });
        let (daemon, kind) = (self.of.daemon.clone(), kind.to_string());
        Arc::new(move || {
            let (daemon, kind) = (daemon.clone(), kind.clone());
            Box::pin(async move {
                let Some(d) = daemon.upgrade() else { return };
                let Some(queue) = d.jobs.runner() else { return };
                let now = EnqueueOptions {
                    unique_key: CRON_KEY.into(),
                    run_now: true,
                    ..EnqueueOptions::default()
                };
                if let Err(err) = queue.enqueue(&kind, now).await {
                    d.logf(&format!("cron {kind}: enqueue: {err}"));
                }
            })
        })
    }

    fn register_client_command(&self, command: &str, _: bool, handler: ClientCommand) {
        let mut client = self.of.registered.client.lock();
        client.insert(command.into(), handler);
    }

    fn register_socket_command(&self, command: &str, handler: SocketCommand) {
        let mut socket = self.of.registered.socket.lock();
        socket.insert(command.into(), handler);
    }

    fn register_catalog_command(&self, name: &str, handler: command::Handler) {
        let mut catalog = self.of.registered.catalog.lock();
        catalog.insert(name.into(), handler);
    }

    fn register_profile_snapshot(&self, snapshot: ProfileSnapshot) -> SnapshotChanged {
        let (fact, name) = (snapshot.fact.clone(), snapshot.snapshot.clone());
        self.of.registered.snapshots.lock().push(snapshot);
        let daemon = self.of.daemon.clone();
        Arc::new(move |mut profiles| {
            let (daemon, fact, name) = (daemon.clone(), fact.clone(), name.clone());
            Box::pin(async move {
                let Some(d) = daemon.upgrade() else { return };
                if profiles.is_empty() {
                    match d.store.list_profiles(false).await {
                        Ok(all) => {
                            profiles.extend(all.into_iter().map(|profile| profile.id.into_inner()))
                        }
                        Err(err) => return d.logf(&format!("profile snapshot {name}: {err}")),
                    }
                }
                let facts = profiles.iter().map(|profile| Event::new(&fact, profile));
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the source of the snapshot changed, not the store, and the adapter supplies its own fact name"
                )]
                d.publish_facts(facts.collect()).await;
            })
        })
    }
}

impl HostSessions for AdapterHost {
    fn get<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<Session>> {
        Box::pin(async move {
            let d = self.d();
            let mut session = d
                .store
                .across_profiles("adapter host resolves a session by id across profiles")
                .session(id)
                .await?;
            if let Some(bot) = d.bot_of_session(session.id.as_str()).await {
                session.bot = Some(bot.id);
            }
            if let Some(routine) = d.routine_of_session(session.id.as_str()).await {
                session.routine = Some(routine);
            }
            Some(session)
        })
    }

    fn list(&self) -> BoxFuture<'_, Vec<Session>> {
        Box::pin(async move {
            self.d()
                .store
                .across_profiles("adapter host lists open sessions across profiles")
                .sessions("")
                .await
        })
    }

    fn holder<'a>(&'a self, profile: &'a str, conversation: &'a str) -> BoxFuture<'a, SessionID> {
        Box::pin(async move {
            let d = self.d();
            d.store
                .for_profile(profile)
                .open_session_holding(conversation)
                .await
        })
    }

    fn stored_conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoredConversation> {
        Box::pin(async move {
            let kept = self
                .d()
                .store
                .across_profiles("adapter host reads conversation for a session id")
                .session_conversation(id)
                .await;
            StoredConversation {
                conversation: kept.native_id,
                path: kept.transcript_path.into_unverified_string(),
            }
        })
    }

    fn conversation_owner<'a>(
        &'a self,
        session: &'a str,
        conversation: &'a str,
    ) -> BoxFuture<'a, SessionID> {
        Box::pin(async move {
            let d = self.d();
            d.store.conversation_owner(session, conversation).await
        })
    }

    fn resolve<'a>(
        &'a self,
        reference: &'a str,
        profile: &'a str,
    ) -> BoxFuture<'a, Result<SessionID, Error>> {
        Box::pin(async move {
            match self.d().resolve_target_session(reference, profile).await {
                Ok(found) => Ok(SessionID::new(found.id)),
                Err(err) => {
                    let unknown = Refusal {
                        code: "session_not_found".into(),
                        message: "The target session was not found".into(),
                        ..Refusal::default()
                    };
                    Err(err.refusal(reference, unknown))
                }
            }
        })
    }

    fn lifetime<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<(ID, Kind, Lifetime)>> {
        Box::pin(async move {
            let (agent, kind, lifetime) = self.d().store.session_lifetime(id).await;
            Some((agent, Kind::from_wire(&kind)?, lifetime))
        })
    }

    fn conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, String> {
        Box::pin(async move { self.d().server_conversation(id).await })
    }

    fn hidden<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.d().hidden(id).await })
    }

    fn mirror_label<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().mirror_label(id).await })
    }

    fn launch_info<'a>(&'a self, id: &'a str, agent: &'a str) -> BoxFuture<'a, SessionLaunchInfo> {
        Box::pin(async move {
            let d = self.d();
            let route = d.intended_approval_route(id).await;
            let intent = d.store.launch_intent(id).await.unwrap_or_default();
            let member = d.crew_member_for_session(id).await;
            SessionLaunchInfo {
                context_cap: d.launch_context_window_cap(id, agent).await,
                approval_route: route,
                attn_remembers: d.attn_remembers_for(id).await,
                awareness_dirs: member.unwrap_or_default().awareness_dirs,
                unprompted: route == Some(ApprovalRoute::Bypass)
                    || !intent.unattended_launch.is_zero(),
            }
        })
    }

    fn is_bots_own_chat<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.d().bot_of_session(id).await.is_some() })
    }

    fn instructions<'a>(
        &'a self,
        id: &'a str,
        agent_tools: bool,
        launch_map: &'a str,
    ) -> BoxFuture<'a, (String, i64)> {
        Box::pin(async move {
            let d = self.d();
            let prepared = d.prepare_launch_context(id, false, agent_tools).await;
            match prepared {
                Ok(prepared) => {
                    let mut launch = prepared.launch;
                    launch.agent_tools = agent_tools;
                    launch.intent_map = launch_map.into();
                    (launch.instructions(), prepared.version)
                }
                Err(err) => {
                    d.logf(&format!("no attn instructions for session {id}: {err}"));
                    (launch_map.into(), d.instructions_version(id).await)
                }
            }
        })
    }

    fn instructions_version<'a>(&'a self, id: &'a str) -> BoxFuture<'a, i64> {
        Box::pin(async move { self.d().instructions_version(id).await })
    }

    fn bot_notes<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        id: &'a str,
        told: BotTold,
    ) -> BoxFuture<'a, (Vec<String>, BotTold)> {
        Box::pin(async move { self.d().bot_notes(ctx, id, told).await })
    }

    fn refuse_start<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.d();
            match d.bot_running(id).await {
                Some(_) => Ok(d.agent_key().await.map(drop)?),
                None => Ok(()),
            }
        })
    }

    fn reload<'a>(&'a self, id: &'a str, cols: u16, rows: u16) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.d();
            d.reload_session(id, cols.into(), rows.into()).await
        })
    }

    fn launch_unconfirmed<'a>(&'a self, id: &'a str, reason: &'a str) -> BoxFuture<'a, ()> {
        self.d().launch_unconfirmed(id, reason);
        Box::pin(ready(()))
    }

    fn ensure_transcript_watcher<'a>(&'a self, id: &'a str, path: &'a str) -> BoxFuture<'a, ()> {
        if let Some(monitor) = self.d().session_monitor(id) {
            monitor.ensure_transcript_watcher(path);
        }
        Box::pin(ready(()))
    }

    fn stop_hook_reported<'a>(
        &'a self,
        terminal: &'a str,
        transcript_path: &'a str,
        running: Vec<BackgroundTask>,
        scheduled: i64,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let stop = StopMessage {
                id: TerminalID::new(terminal),
                transcript_path: transcript_path.into(),
                background_tasks: Some(running),
                scheduled_work: Some(scheduled),
                ..StopMessage::default()
            };
            self.d().stop_hook_reported(stop).await;
        })
    }

    fn finish_usage<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(monitor) = self.d().session_monitor(id) {
                monitor.finish_usage().await;
            }
        })
    }

    fn remote<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { !self.d().session_place(id).await.outpost().is_empty() })
    }

    fn primary_terminal<'a>(&'a self, id: &'a str) -> BoxFuture<'a, TerminalID> {
        Box::pin(async move { self.d().primary_terminal(id).await })
    }

    fn showing(&self, terminal: &str) -> Option<SessionID> {
        self.d().terminals.showing(terminal).map(SessionID::new)
    }

    fn channel_up<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.d().channel_reach(id).await.up })
    }

    fn evidence(&self, id: &str) -> Option<SessionEvidence> {
        let monitor = self.d().session_monitor(id)?;
        let evidence = monitor.evidence();
        let core = monitor.snapshot().record.core;
        let status = evidence.terminal.program_status.as_ref();
        let conversation = &evidence.conversation;
        Some(SessionEvidence {
            turn_open: conversation.turn_open,
            tool_open: conversation.tool_open,
            compacting: conversation.compacting,
            turn_ended: attn_session_monitor::prompt_ready(&core.state, &core.state_reason),
            terminal_claims_working: status.is_some_and(|status| {
                status.source == Source::ProgramStatus && status.claim == Claim::Busy
            }),
            follows_server: status.is_some_and(|status| status.source == Source::AppServer),
        })
    }

    fn trace_server_status(&self, id: &str, turn: Turn, at: SystemTime) {
        let status = match turn {
            Turn::Running => pty::PROGRAM_WORKING,
            Turn::Approval => pty::PROGRAM_BLOCKED_PERMISSION,
            Turn::Question => pty::PROGRAM_BLOCKED_QUESTION,
            _ => pty::PROGRAM_IDLE,
        };
        let origin = Origin {
            source: Source::AppServer.to_string(),
            detail: String::new(),
            observed_at: Some(at),
        };
        self.d().trace_state_evidence(id, origin, status);
    }

    fn begin_launch<'a>(
        &'a self,
        id: &'a str,
        owner: &'a str,
        run: &'a str,
        route: &'a str,
    ) -> BoxFuture<'a, ()> {
        if let Some(monitor) = self.d().session_monitor(id) {
            monitor.begin_launch(owner, run, route);
        }
        Box::pin(ready(()))
    }

    fn restore_run<'a>(&'a self, id: &'a str, run: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(monitor) = self.d().session_monitor(id) {
                let run = attn_session_monitor::RunRecord {
                    id: run.into(),
                    ..Default::default()
                };
                monitor.restore_run(run).await;
            }
        })
    }

    fn last_turn<'a>(&'a self, id: &'a str, run: &'a str) -> BoxFuture<'a, u64> {
        let record = self.d().session_monitor(id).map(|m| m.run_record());
        let of_the_run = record.filter(|record| record.id == run);
        Box::pin(ready(of_the_run.map_or(0, |record| record.sequence)))
    }
}

impl HostTerminals for AdapterHost {
    fn live<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(async move { self.d().live_terminals().await })
    }

    fn local_live<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(ready(self.d().local_live_terminals()))
    }

    fn start<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        spec: TerminalSpec,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.d();
            let login_shell_env = d.launch_env(ctx).await?;
            let agent = match spec.agent.is_empty() {
                true => spec.id.as_str().to_owned(),
                false => spec.agent,
            };
            static CALLERS: OnceLock<Vec<CallerEnv>> = OnceLock::new();
            let callers = CALLERS.get_or_init(builtinfacts::caller_envs);
            let own = ["ATTN_TERMINAL_ID", "ATTN_SESSION_ID", "ATTN_AGENT"].map(String::from);
            let unset = own.into_iter().chain(caller_env_keys(callers));
            let mut agent_env: Vec<String> = unset.map(|key| format!("{key}=")).collect();
            agent_env.extend(spec.env);
            let options = SpawnOptions {
                id: spec.id.into_inner(),
                agent,
                label: spec.label,
                cols: 80,
                rows: 24,
                executable: spec.executable,
                agent_argv: spec.argv,
                agent_env,
                login_shell_env,
                daemon_env: self.of.routing_env.clone(),
                ..SpawnOptions::default()
            };
            let (starting, owner, ctx) = (d.clone(), self.owner.clone(), ctx.clone());
            checkout::with_ready(&spec.dir, |dir| async move {
                let (tell, started) = tokio::sync::oneshot::channel();
                d.life.go("startAdapterTerminal", async move {
                    let started = starting.start_adapter_terminal(&ctx, &owner, &dir, options);
                    let _ = tell.send(started.await);
                });
                started
                    .await
                    .unwrap_or_else(|_| Err(attnd_state::daemon::STOPPING.into()))
            })
            .await
        })
    }

    fn require_startable<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { self.d().require_launchable_host(ctx).await })
    }

    fn adopt<'a>(&'a self, _: &'a CancelCtx, terminal: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let d = self.d();
            d.adopt_adapter_terminal(&self.owner, terminal).await;
        })
    }

    fn owned<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            match self.d().adapter_terminal_owner(terminal).await {
                AdapterTerminal::Of(owner) => owner == self.owner,
                AdapterTerminal::No | AdapterTerminal::Unread => self.owner.is_empty(),
            }
        })
    }

    fn info<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<Option<TerminalInfo>, Error>> {
        Box::pin(async move {
            let backend = self.d().backend.clone();
            let info = backend.session_info(ctx, terminal).await;
            let info = info.map_err(of_terminal)?;
            let params = backend.session_launch_params(terminal).await;
            Ok(Some(TerminalInfo {
                running: info.running,
                pid: info.pid,
                cols: info.cols,
                rows: info.rows,
                executable: params.map(|params| params.executable).unwrap_or_default(),
            }))
        })
    }

    fn kill<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        signal: i32,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let backend = self.d().backend.clone();
            let killed = backend.kill(ctx, terminal, signal).await;
            killed.map_err(of_terminal)
        })
    }

    fn remove<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.d();
            d.forget_adapter_terminal(terminal).await;
            match d.backend.remove(ctx, terminal).await {
                Err(err) if !err.gone() => Err(err.into()),
                _ => Ok(()),
            }
        })
    }

    fn remove_exited<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        exited: Exited,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.d();
            let removed = d.remove_exited_runtime(ctx, terminal, &exited.lifecycle);
            Ok(removed.await?)
        })
    }
}

impl HostNotifications for AdapterHost {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Notification>, Error>> {
        Box::pin(async move {
            let records = self
                .d()
                .store
                .across_profiles("adapter host lists notifications across profiles")
                .notifications("")
                .await?;
            let shown = records.into_iter().map(|kept| Notification {
                id: kept.id,
                kind: kept.kind,
                severity: kept.severity.as_str().into(),
                title: kept.title,
                body: kept.body,
                trigger: kept.trigger,
                impact: kept.impact,
                source_kind: kept.source_kind,
                source_id: kept.source_id,
                actions: Vec::new(),
            });
            Ok(shown.collect())
        })
    }

    fn ensure(&self, notification: Notification) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let d = self.d();
            let actions = notification.actions.into_iter();
            let actions = actions.map(|action| NotificationAction {
                kind: action.kind,
                label: action.label,
                ..NotificationAction::default()
            });
            let record = NotificationRecord {
                id: notification.id,
                kind: notification.kind,
                severity: normalize_notification_severity(&notification.severity),
                title: notification.title,
                body: notification.body,
                trigger: notification.trigger,
                impact: notification.impact,
                actions: Some(actions.collect()),
                source_kind: notification.source_kind,
                source_id: notification.source_id,
                ..NotificationRecord::default()
            };
            let now = d.clock.wall();
            let kept = d
                .store
                .ensure_notification(record, now, NOTIFICATION_CREATED);
            if kept.await?.1 {
                d.announce_committed().await;
            }
            Ok(())
        })
    }

    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.d();
            let now = d.clock.wall();
            if d.store
                .resolve_notification(id, now, NOTIFICATION_READ)
                .await?
            {
                d.announce_committed().await;
            }
            Ok(())
        })
    }
}

impl HostApprovalRules for AdapterHost {
    fn in_scope<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<Vec<ApprovalRule>, Error>> {
        Box::pin(async move {
            let d = self.d();
            let row = d
                .store
                .across_profiles("session gives the profile for its approval rules")
                .session(session)
                .await;
            let row = row.ok_or_else(|| format!("session {session} is not open"))?;
            let rules = d
                .store
                .approval_rules_in_scope(row.profile_id.as_str(), &row.id);
            Ok(rules.await?)
        })
    }

    fn keep<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        scope: &'a str,
        tool: &'a str,
        patterns: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<ApprovalRule>, Error>> {
        Box::pin(async move {
            let d = self.d();
            let keep = ApprovalRulesKeepMessage {
                session_id: SessionID::new(session),
                scope: attn_protocol::ApprovalRuleScope::from_wire(scope),
                tool: tool.into(),
                patterns: patterns.to_vec(),
                ..ApprovalRulesKeepMessage::default()
            };
            let kept: ApprovalRulesKeepResult = d.call(ctx, keep).await?;
            Ok(kept.rules)
        })
    }
}

impl HostProfiles for AdapterHost {
    fn list(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        Box::pin(async move {
            let all = self.d().store.list_profiles(false).await?;
            Ok(all
                .into_iter()
                .map(|profile| profile.id.into_inner())
                .collect())
        })
    }

    fn resolve<'a>(
        &'a self,
        caller: &'a str,
        requested: &'a attn_protocol::ProfileRef,
    ) -> BoxFuture<'a, Result<NamedProfile, Error>> {
        Box::pin(async move {
            let profile = self
                .d()
                .resolve_garden_profile(caller, requested, "")
                .await?;
            Ok(NamedProfile {
                id: profile.id,
                name: profile.name,
            })
        })
    }
}

impl ServerRecords for AdapterHost {
    fn terminal_views<'a>(
        &'a self,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TerminalView>, Error>> {
        Box::pin(async move {
            let views = self.d().store.terminal_views(kind).await?;
            let views = views.into_iter().map(|view| TerminalView {
                terminal: view.terminal_id,
                kind: view.link,
                profile: view.profile_id,
            });
            Ok(views.collect())
        })
    }

    fn save_terminal_view(&self, view: TerminalView) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let view = attn_store::TerminalView {
                terminal_id: view.terminal,
                link: view.kind,
                profile_id: view.profile,
            };
            Ok(self.d().store.save_terminal_view(view).await?)
        })
    }

    fn delete_terminal_view<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { Ok(self.d().store.delete_terminal_view(terminal).await?) })
    }
}

/// A harness's one-shot call that attn counts as its own.
pub struct CountedOneShot(pub HeadlessCall);

impl OneShot for CountedOneShot {
    fn run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>> {
        Box::pin(self.0.run(ctx, req))
    }
}
