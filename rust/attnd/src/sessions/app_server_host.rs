//! The daemon, as the adapters of the harnesses see it.

use std::collections::{HashMap, HashSet};
use std::future::ready;
use std::io::{self, ErrorKind};
use std::process::Stdio;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, SystemTime};

use attn_adapters::builtinfacts;
use attn_foundation::command::{self, Refusal};
use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::launchenv::merge_environment;
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_harness::harness::{
    AgentTools, BinaryRun, BotTold, CallerEnv, ClientCommand, CronJob, EnqueueNow, Events,
    Executable, Exited, FileConversations, Health, Host, HostApprovalRules, HostNotifications,
    HostProfiles, HostSessions, HostTerminals, ID, Kind, Lifetime, McpServer, NamedProfile,
    Notification, OneShot, ProfileSnapshot, ServerRecords, SessionEvidence, SessionID,
    SessionLaunchInfo, ShellRun, ShellTile, SnapshotChanged, SocketCommand, StoredConversation,
    TerminalID, TerminalInfo, TerminalSpec, TerminalView, Turn, caller_env_keys, environ,
};
use attn_harness::harness::{OneShotFailure, OneShotRequest, OneShotResult};
use attn_harness::headless::Task;
use attn_harness::sessionstate::{Claim, Source};
use attn_harness::{Error, RawJson};
use attn_machine::jobs::{self, CRON_KEY, EnqueueOptions};
use attn_machine::supervise::describe;
use attn_protocol::{
    ApprovalRule, ApprovalRulesKeepMessage, ApprovalRulesKeepResult, BackgroundTask,
    CodexMachineMessage, Response, Session, StopMessage,
};
use attn_rt::bus::Event;
use attn_rt::golang::url::query_escape;
use attn_rt::socket::listen_atomically;
use attn_rt::{CancelCtx, Clock, Lifetime as Life, process};
use attn_session_monitor::Origin;
use attn_store::{NotificationAction, NotificationRecord, NotificationSeverity};
use attn_terminals::pty;
use attn_terminals::ptybackend::{self, Kind as PtyError, SpawnOptions};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use tokio::net::UnixListener;

use super::adapter_terminals::AdapterTerminal;
use super::harness_events::HarnessEvents;
use crate::agents::SHOWS_OF_LAUNCH;
use crate::daemon::Daemon;
use crate::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ};
use crate::monitor::HeadlessCall;

/// What the adapters registered while they were built. The daemon serves each under a name of its own.
#[derive(Default)]
pub struct Registered {
    pub client: Mutex<HashMap<String, ClientCommand>>,
    pub socket: Mutex<HashMap<String, SocketCommand>>,
    pub catalog: Mutex<HashMap<String, command::Handler>>,
    pub snapshots: Mutex<Vec<ProfileSnapshot>>,
    pub crons: Mutex<Vec<HarnessCron>>,
}

#[derive(Clone)]
pub struct HarnessCron {
    pub kind: String,
    pub interval: Duration,
    pub run_on_start: bool,
    run: CronJob,
}

impl HarnessCron {
    pub fn handler(&self) -> jobs::Handler {
        let run = self.run.clone();
        Arc::new(move |ctx, _| {
            let run = run(ctx);
            Box::pin(async move {
                match run.await {
                    Ok(()) => Ok(String::new()),
                    Err(err) => Err(err.to_string().into()),
                }
            })
        })
    }
}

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
    of: HostParts,
    /// Whose the terminals are that the adapter starts.
    owner: String,
    events: HarnessEvents,
}

impl AdapterHost {
    pub fn new(of: &HostParts, owner: &str) -> Arc<AdapterHost> {
        Arc::new(AdapterHost {
            of: of.clone(),
            owner: owner.into(),
            events: HarnessEvents::new(of.daemon.clone()),
        })
    }

    pub fn d(&self) -> Arc<Daemon> {
        let daemon = self.of.daemon.upgrade();
        daemon.expect("an adapter runs while its daemon does")
    }
}

fn not_found() -> Error {
    io::Error::from(ErrorKind::NotFound).into()
}

/// The error of the terminal host, or that the terminal is not there.
fn of_terminal(err: ptybackend::Error) -> Error {
    match err.is(PtyError::SessionNotFound) {
        true => not_found(),
        false => err.into(),
    }
}

/// A start still needs a limit of its own. A year is past every start that ends.
const LONGEST_START: Duration = Duration::from_secs(365 * 24 * 60 * 60);

async fn run_binary(ctx: &CancelCtx, binary: &str, args: &[&str], env: Vec<String>) -> BinaryRun {
    let mut command = process::command(binary);
    let env = env.iter().filter_map(|entry| entry.split_once('='));
    command.args(args).env_clear().envs(env).kill_on_drop(true);
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let refused = |output, why: String, stderr: &[u8]| {
        let (args, stderr) = (args.join(" "), String::from_utf8_lossy(stderr));
        let words = format!("{binary} {args}: {why}: {}", stderr.trim());
        BinaryRun {
            output,
            ended: Err(words.into()),
        }
    };
    let run = async {
        let child = process::spawn(LONGEST_START, command).await?;
        child.wait_with_output().await
    };
    match ctx.wait(run).await {
        Err(err) => BinaryRun {
            output: Vec::new(),
            ended: Err(err.into()),
        },
        Ok(Err(err)) => refused(Vec::new(), attn_rt::golang::text::os_error(&err), b""),
        Ok(Ok(done)) if done.status.success() => BinaryRun {
            output: done.stdout,
            ended: Ok(()),
        },
        Ok(Ok(done)) => {
            let why = describe(done.status);
            refused(done.stdout, why, &done.stderr)
        }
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

    fn chat_tools<'a>(
        &'a self,
        session: &'a str,
        shows: &'a str,
    ) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(async move {
            let mut tools = self.d().tools_of_chat(session).await?;
            if !shows.is_empty() {
                let shows = query_escape(shows);
                tools.url.push_str(&format!("?{SHOWS_OF_LAUNCH}={shows}"));
            }
            Some(tools)
        })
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
                        Ok(all) => profiles.extend(all.into_iter().map(|profile| profile.id)),
                        Err(err) => return d.logf(&format!("profile snapshot {name}: {err}")),
                    }
                }
                let facts = profiles.iter().map(|profile| Event::new(&fact, profile));
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the source of the snapshot changed, not the store"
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
            let mut session = d.store.session(id).await?;
            if let Some(bot) = d.bot_of_session(&session.id).await {
                session.bot = Some(bot.id);
            }
            if let Some(routine) = d.routine_of_session(&session.id).await {
                session.routine = Some(routine);
            }
            Some(session)
        })
    }

    fn list(&self) -> BoxFuture<'_, Vec<Session>> {
        Box::pin(async move { self.d().store.sessions("").await })
    }

    fn holder<'a>(&'a self, profile: &'a str, conversation: &'a str) -> BoxFuture<'a, SessionID> {
        Box::pin(async move {
            let d = self.d();
            d.store.open_session_holding(profile, conversation).await
        })
    }

    fn stored_conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoredConversation> {
        Box::pin(async move {
            let kept = self.d().store.session_conversation(id).await;
            StoredConversation {
                conversation: kept.native_id,
                path: kept.transcript_path,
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
                Ok(found) => Ok(found.id),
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
            Some((agent, Kind::read(&kind)?, lifetime))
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
                crew_bound: member.is_some(),
                awareness_dirs: member.unwrap_or_default().awareness_dirs,
                unprompted: route == Some(ApprovalRoute::Bypass)
                    || !intent.unattended_launch.is_zero(),
            }
        })
    }

    fn bot_chat_shows<'a>(&'a self, id: &'a str) -> BoxFuture<'a, String> {
        Box::pin(async move { self.d().bot_chat_shows(id).await })
    }

    fn instructions<'a>(
        &'a self,
        id: &'a str,
        agent_tools: bool,
        launch_map: &'a str,
        shows: &'a str,
    ) -> BoxFuture<'a, (String, i64)> {
        Box::pin(async move {
            let d = self.d();
            let prepared = d
                .prepare_launch_context(id, false, agent_tools, shows)
                .await;
            match prepared {
                Ok(prepared) => {
                    let mut launch = prepared.launch;
                    launch.agent_tools = agent_tools;
                    launch.intent_map = launch_map.into();
                    (launch.instructions(), prepared.version)
                }
                Err(err) => {
                    d.logf(&format!("no attn instructions for session {id}: {err}"));
                    (launch_map.into(), d.instructions_version(id, shows).await)
                }
            }
        })
    }

    fn instructions_version<'a>(&'a self, id: &'a str, shows: &'a str) -> BoxFuture<'a, i64> {
        Box::pin(async move { self.d().instructions_version(id, shows).await })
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
                id: terminal.into(),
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
        self.d().terminals.showing(terminal)
    }

    fn channel_up<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.d().channel_reach(id).await.up })
    }

    fn evidence(&self, id: &str) -> Option<SessionEvidence> {
        let monitor = self.d().session_monitor(id)?;
        let evidence = monitor.evidence();
        let state = monitor.snapshot().state;
        let status = evidence.terminal.program_status.as_ref();
        let conversation = &evidence.conversation;
        Some(SessionEvidence {
            turn_open: conversation.turn_open,
            tool_open: conversation.tool_open,
            compacting: conversation.compacting,
            turn_ended: attn_session_monitor::prompt_ready(&state.state, &state.reason),
            observed_completion: monitor.observed_server_completion(),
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
                true => spec.id.clone(),
                false => spec.agent,
            };
            static CALLERS: OnceLock<Vec<CallerEnv>> = OnceLock::new();
            let callers = CALLERS.get_or_init(builtinfacts::caller_envs);
            let own = ["ATTN_TERMINAL_ID", "ATTN_SESSION_ID", "ATTN_AGENT"].map(String::from);
            let unset = own.into_iter().chain(caller_env_keys(callers));
            let mut agent_env: Vec<String> = unset.map(|key| format!("{key}=")).collect();
            agent_env.extend(spec.env);
            let cwd = d.ready_directory(&spec.dir).await?;
            let options = SpawnOptions {
                id: spec.id,
                agent,
                label: spec.label,
                cwd,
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
            let (tell, started) = tokio::sync::oneshot::channel();
            d.life.go("startAdapterTerminal", async move {
                let started = starting.start_adapter_terminal(&ctx, &owner, options).await;
                let _ = tell.send(started);
            });
            started
                .await
                .unwrap_or_else(|_| Err(crate::daemon::STOPPING.into()))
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
            let records = self.d().store.notifications("").await?;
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
                severity: NotificationSeverity::normalize(&notification.severity),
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
            let row = d.store.session(session).await;
            let row = row.ok_or_else(|| format!("session {session} is not open"))?;
            let rules = d.store.approval_rules_in_scope(&row.profile_id, &row.id);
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
                session_id: session.into(),
                scope: scope.into(),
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
            Ok(all.into_iter().map(|profile| profile.id).collect())
        })
    }

    fn resolve<'a>(
        &'a self,
        caller: &'a str,
        requested: &'a str,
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

/// The message of a socket command with the caller's profile where it names none.
#[expect(dead_code, reason = "the commands of the adapters are not served yet")]
pub fn in_caller_profile(message: serde_json::Value, profile: &str) -> RawJson {
    let mut message = message;
    let field = match message["cmd"].as_str().unwrap_or_default() {
        "codex_status" | "codex_machines" => "profile",
        "restart_shared_codex" => "profile_id",
        _ => "",
    };
    let named = message[field]
        .as_str()
        .is_some_and(|named| !named.trim().is_empty());
    if !profile.is_empty() && !field.is_empty() && !named {
        message[field] = profile.into();
    }
    RawJson::new(message.to_string())
}

/// A harness's one-shot call that attn counts as its own.
struct CountedOneShot(HeadlessCall);

impl OneShot for CountedOneShot {
    fn run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>> {
        Box::pin(self.0.run(ctx, req))
    }
}
