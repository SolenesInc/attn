use std::sync::Arc;

use attn_harness::RawJson;
use attn_harness::harness::{
    Compaction, CompactionResult, Move, Prompt, Receipt, Reporter, ToolUse, Turn, TurnEvent,
};
use attn_protocol::Session;
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, gojson};
use attn_session_monitor::Monitor;
use attn_terminals::ptybackend::ExitInfo;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::jsonrpc_peer::{INVALID_REQUEST, METHOD_NOT_FOUND, Message};
use super::registry::{DriverRegistration, normalize_agent, valid_capabilities};
use super::rpc::Connection;
use super::runtime::variables;
use super::skill_dirs;
use crate::daemon::facts::PLUGIN_DRIVER_REGISTERED;
use crate::daemon::{Daemon, STOPPING};

/// A run that a plugin's agent is in, for the plugin to take up again. Go names the terminal a session.
#[derive(Clone, Debug, Serialize)]
pub struct ActiveRun {
    session_id: String,
    run_id: String,
    #[serde(skip_serializing_if = "RawJson::is_empty")]
    metadata: RawJson,
    seq: u64,
}

#[derive(Serialize)]
struct Registered {
    ok: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    active_runs: Vec<ActiveRun>,
}

#[derive(Serialize)]
struct Done {}

#[derive(Serialize)]
struct Verdict {
    verdict: String,
}

gojson::from_json! {
    #[derive(Clone)]
    struct Run {
        #[serde(rename = "session_id")]
        terminal: String,
        run_id: String,
    }

    #[derive(Clone)]
    struct State {
        run_id: String,
        seq: u64,
        state: String,
        only_if_unknown: bool,
    }

    #[derive(Clone)]
    struct Stop {
        run_id: String,
        seq: u64,
        verdict: String,
    }

    #[derive(Clone)]
    struct Metadata {
        run_id: String,
        seq: u64,
        metadata: RawJson as "RawJson::deserialize",
        resume_session_id: String,
    }

    struct PullRequest {
        url: String,
    }

    #[derive(Clone)]
    struct TranscriptPath {
        run_id: String,
        path: String,
    }

    #[derive(Clone)]
    struct Title {
        title: String,
    }

    #[derive(Clone)]
    struct Prompted {
        text: String,
    }

    struct ClassifyStop {
        assistant_text: String,
    }

    struct Compacted {
        input_id: String,
        conversation_id: String,
        outcome: String,
        reason: String,
    }
}

/// What a plugin said of a run, checked. It waits while the run's launch is under way.
#[derive(Clone)]
enum Report {
    State(State),
    Metadata(Metadata),
    TranscriptPath(TranscriptPath),
    Title(String),
    Prompt(String),
}

enum Answer {
    Now(RawJson),
    /// Once the daemon has done what the report asked for.
    After(Receipt),
}

impl Answer {
    fn done() -> Answer {
        Answer::Now(RawJson::new("{}"))
    }
}

fn params<T: DeserializeOwned>(message: &Message) -> Result<T, String> {
    let text = message.params.text().as_bytes();
    let decoded = gojson::parse(text);
    decoded.map_err(|err| format!("decode {} params: {err}", message.method))
}

fn turn_of(state: &str) -> Option<Turn> {
    Some(match state.trim() {
        "unknown" => Turn::Unknown,
        "working" => Turn::Running,
        "pending_approval" => Turn::Approval,
        "waiting_input" => Turn::Question,
        "idle" => Turn::Ended,
        _ => return None,
    })
}

fn check_cursor(run: &str, seq: u64) -> Result<(), String> {
    if run.trim().is_empty() {
        return Err("run_id is required".into());
    }
    if seq == 0 {
        return Err("seq must be greater than zero".into());
    }
    Ok(())
}

/// None for a method that carries no report which can wait.
fn read_report(message: &Message) -> Option<Result<Report, String>> {
    Some(match message.method.as_str() {
        "session.report_state" => params(message).and_then(|report: State| {
            if turn_of(&report.state).is_none() {
                return Err(format!(
                    "unsupported session state {}",
                    quote(&report.state)
                ));
            }
            check_cursor(&report.run_id, report.seq)?;
            Ok(Report::State(report))
        }),
        "session.report_stop" => params(message).and_then(|report: Stop| {
            let verdict = report.verdict.trim();
            if !["idle", "waiting_input", "unknown"].contains(&verdict) {
                return Err(format!(
                    "unsupported stop verdict {}",
                    quote(&report.verdict)
                ));
            }
            check_cursor(&report.run_id, report.seq)?;
            Ok(Report::State(State {
                state: verdict.into(),
                run_id: report.run_id,
                seq: report.seq,
                only_if_unknown: false,
            }))
        }),
        "session.report_metadata" => params(message).and_then(|report: Metadata| {
            if report.metadata.is_empty() {
                return Err("session.report_metadata metadata must be valid JSON".into());
            }
            check_cursor(&report.run_id, report.seq)?;
            Ok(Report::Metadata(report))
        }),
        "session.report_transcript_path" => params(message).and_then(|report: TranscriptPath| {
            let path = report.path.trim().to_string();
            if path.is_empty() {
                return Err("session.report_transcript_path path is required".into());
            }
            if !filepath::is_abs(&path) {
                let path = quote(&path);
                return Err(format!(
                    "session.report_transcript_path path {path} must be absolute"
                ));
            }
            Ok(Report::TranscriptPath(TranscriptPath { path, ..report }))
        }),
        "session.report_title" => params(message).and_then(|report: Title| {
            let words: Vec<&str> = report.title.split_whitespace().collect();
            match words.is_empty() {
                true => Err("session.report_title title is required".into()),
                false => Ok(Report::Title(words.join(" "))),
            }
        }),
        "session.report_prompt" => {
            params(message).and_then(|report: Prompted| match report.text.trim() {
                "" => Err("session.report_prompt text is required".into()),
                text => Ok(Report::Prompt(text.into())),
            })
        }
        _ => return None,
    })
}

impl Daemon {
    pub(super) async fn active_plugin_runs(&self, plugin: &str) -> Vec<ActiveRun> {
        let mut runs = Vec::new();
        for run in self.store.agent_driver_runs(plugin).await {
            let is_json = gojson::parse::<serde::de::IgnoredAny>(run.metadata.as_bytes()).is_ok();
            runs.push(ActiveRun {
                session_id: self.primary_terminal(&run.session_id).unwrap_or_default(),
                run_id: run.run_id,
                metadata: RawJson::new(if is_json { run.metadata } else { String::new() }),
                seq: run.seq,
            });
        }
        runs
    }

    pub(super) async fn handle_plugin_method(
        self: &Arc<Self>,
        plugin: &Arc<Connection>,
        message: Message,
    ) {
        let id = &message.id;
        if message.id_key().is_empty() {
            let why = "plugin method calls require an id";
            return plugin
                .send(&Message::failure(id, INVALID_REQUEST, why))
                .await;
        }
        let answered = match message.method.as_str() {
            "attn.classify_stop" => {
                if let Err(why) = self.take_stop_to_classify(plugin, &message).await {
                    plugin
                        .send(&Message::failure(id, INVALID_REQUEST, why))
                        .await;
                }
                return;
            }
            "driver.register" => self.take_driver_registration(plugin, &message).await,
            "session.report_compaction" => self.take_compaction_report(plugin, &message).await,
            "session.report_pull_request" => self.take_pull_request(plugin, &message).await,
            _ => match read_report(&message) {
                Some(Ok(report)) => self.take_report(plugin, &message, report).await,
                Some(Err(why)) => Err(why),
                None => {
                    let why = format!("unknown method {}", quote(&message.method));
                    self.log_refused_method(plugin, &message, &why);
                    return plugin
                        .send(&Message::failure(id, METHOD_NOT_FOUND, why))
                        .await;
                }
            },
        };
        match answered {
            Ok(Answer::Now(result)) => plugin.send(&Message::result(id, &result)).await,
            Err(why) => self.refuse_plugin_method(plugin, &message, &why).await,
            Ok(Answer::After(receipt)) => {
                let (d, waits, refused) = (self.clone(), plugin.clone(), message.clone());
                let acknowledge = async move {
                    match receipt(d.life.ctx().clone()).await {
                        Ok(()) => waits.send(&Message::result(&message.id, &Done {})).await,
                        Err(err) => {
                            d.refuse_plugin_method(&waits, &message, &err.to_string())
                                .await;
                        }
                    }
                };
                if !self.life.go("acknowledgePluginConversation", acknowledge) {
                    self.refuse_plugin_method(plugin, &refused, STOPPING).await;
                }
            }
        }
    }

    fn log_refused_method(&self, plugin: &Connection, message: &Message, why: &str) {
        let (method, name) = (&message.method, &plugin.name);
        self.logf(&format!(
            "plugin request {method} from plugin {name} failed: {why}"
        ));
    }

    async fn refuse_plugin_method(&self, plugin: &Connection, message: &Message, why: &str) {
        self.log_refused_method(plugin, message, why);
        plugin
            .send(&Message::failure(&message.id, INVALID_REQUEST, why))
            .await;
    }

    async fn take_driver_registration(
        self: &Arc<Self>,
        plugin: &Arc<Connection>,
        message: &Message,
    ) -> Result<Answer, String> {
        let registration: DriverRegistration = params(message)?;
        self.register_plugin_driver(plugin, &registration).await?;
        let (name, agent) = (&plugin.name, normalize_agent(&registration.agent));
        self.logf(&format!(
            "plugin driver registered plugin={name} agent={agent}"
        ));
        self.resolve_plugin_driver_routes(name, &agent).await;
        self.push_monitor_policies().await;
        self.publish_fact(PLUGIN_DRIVER_REGISTERED, name).await;
        if let Some(home) = self.role.context() {
            let d = self.clone();
            self.life.go("reviveAgentsOfRegisteredDriver", async move {
                if !d.is_recovering() {
                    d.revive_recoverable_agents(&home, "").await;
                }
            });
        }
        let registered = Registered {
            ok: true,
            active_runs: self.active_plugin_runs(name).await,
        };
        let registered = attn_rt::golang::json(&registered).map_err(|err| err.to_string())?;
        Ok(Answer::Now(RawJson::new(registered)))
    }

    async fn register_plugin_driver(
        self: &Arc<Self>,
        plugin: &Arc<Connection>,
        registration: &DriverRegistration,
    ) -> Result<(), String> {
        valid_capabilities(&registration.capabilities)?;
        for dir in &registration.skill_dirs {
            dir.validate()?;
        }
        let registry = self.plugins.registry();
        if !registry.is_current(plugin) {
            return Err(format!("plugin {} is not connected", quote(&plugin.name)));
        }
        let brings_skills = !registration.skill_dirs.is_empty();
        if brings_skills {
            let (dirs, env) = (
                registration.skill_dirs.clone(),
                variables(&self.plugin_command_env(&[]).await),
            );
            let skills_dirs = move |home_dir: &str| {
                let lookup = |name: &str| env.get(name).cloned().unwrap_or_default();
                skill_dirs::resolve(&dirs, &lookup, home_dir)
            };
            self.ensure_enabled_workflow_skills_in(Box::new(skills_dirs))
                .await;
        }
        registry.register_driver(plugin, registration)?;
        if brings_skills {
            self.ensure_plugin_skills().await;
        }
        Ok(())
    }

    async fn resolve_plugin_driver_routes(self: &Arc<Self>, plugin: &str, agent: &str) {
        let Some(route) = self.run_route(agent, plugin) else {
            return;
        };
        for run in self.store.agent_driver_runs(plugin).await {
            let id = &run.session_id;
            let session = self.store.session(id).await;
            if session.is_none_or(|session| session.agent != agent) {
                continue;
            }
            if let Some(monitor) = self.monitors.of(id) {
                monitor.resolve_route(plugin, &run.run_id, &route).await;
            }
            self.kick_session_inbox_addresses(id.clone());
            self.kick_compacting_close(id).await;
        }
    }

    /// Whether a connected plugin has registered the harness.
    pub fn has_driver(&self, agent: &str) -> bool {
        self.plugins.registry().has_driver(agent)
    }

    /// Ends when the next plugin registers a harness after the call.
    pub fn next_driver_registration(&self) -> impl Future<Output = ()> + use<> {
        self.plugins.registry().next_registration()
    }

    /// The session that the plugin's report is about, once the plugin may report on the run.
    async fn authorize_plugin_session_report(
        &self,
        plugin: &Arc<Connection>,
        id: &str,
        run: &str,
    ) -> Result<Session, String> {
        if !self.plugins.registry().is_current(plugin) {
            return Err("plugin connection is no longer active".into());
        }
        let session = self.store.session(id).await;
        let session = session.ok_or_else(|| format!("unknown session {}", quote(id)))?;
        let cursor = self.store.agent_driver_run(id).await;
        let run = run.trim();
        if cursor.plugin_name != plugin.name || cursor.run_id != run {
            let (plugin, run, id) = (quote(&plugin.name), quote(run), quote(id));
            return Err(format!(
                "plugin {plugin} does not own active run {run} for session {id}"
            ));
        }
        Ok(session)
    }

    async fn take_stop_to_classify(
        self: &Arc<Self>,
        plugin: &Arc<Connection>,
        message: &Message,
    ) -> Result<(), String> {
        let ClassifyStop { assistant_text } = params(message)?;
        let text = assistant_text.trim().to_string();
        if text.is_empty() {
            return Err("assistant_text is required".into());
        }
        let run: Run = params(message)?;
        let id = self.session_in_terminal(&run.terminal).await;
        let session = self
            .authorize_plugin_session_report(plugin, &id, &run.run_id)
            .await?;
        if let Some(monitor) = self.monitors.of(&id) {
            monitor.record_run_answer(&text);
        }
        let (d, plugin, answers) = (self.clone(), plugin.clone(), message.id.clone());
        let (_, held) = self.clock.hold_under(&CancelCtx::background());
        self.life.go("classifyPluginStop", async move {
            let _held = held;
            let verdict = d.classify_plugin_stop(&session, &text).await;
            let verdict = verdict.unwrap_or_else(|_| "unknown".into());
            plugin
                .send(&Message::result(&answers, &Verdict { verdict }))
                .await;
        });
        Ok(())
    }

    async fn take_compaction_report(
        self: &Arc<Self>,
        plugin: &Arc<Connection>,
        message: &Message,
    ) -> Result<Answer, String> {
        let bare = |err: String| {
            let prefix = format!("decode {} params: ", message.method);
            err.strip_prefix(&prefix).map(String::from).unwrap_or(err)
        };
        let run: Run = params(message).map_err(bare)?;
        let report: Compacted = params(message).map_err(bare)?;
        let session = self.session_in_terminal(&run.terminal).await;
        self.authorize_plugin_session_report(plugin, &session, &run.run_id)
            .await?;
        let conversation = self.store.session_conversation(&session).await.native_id;
        let input = &report.input_id;
        if conversation != report.conversation_id
            || !self.compaction_matches(&session, input, &plugin.name, &run.run_id, &conversation)
        {
            return Err(
                "compaction report does not match the pending run, input and conversation".into(),
            );
        }
        let (result, reason) = match report.outcome.as_str() {
            "busy" => (CompactionResult::Busy, report.reason),
            "completed" => (CompactionResult::Compacted, String::new()),
            "failed" if report.reason.is_empty() => {
                (CompactionResult::Failed, "plugin compaction failed".into())
            }
            "failed" => (CompactionResult::Failed, report.reason),
            outcome => {
                return Err(format!("unsupported compaction outcome {}", quote(outcome)));
            }
        };
        let compaction = Compaction {
            input: report.input_id,
            result,
            reason,
            ..Compaction::default()
        };
        if let Some(events) = self.harness_events() {
            events.compaction(&session, compaction).await;
        }
        Ok(Answer::done())
    }

    async fn take_pull_request(
        self: &Arc<Self>,
        plugin: &Arc<Connection>,
        message: &Message,
    ) -> Result<Answer, String> {
        let (run, PullRequest { url }): (Run, _) = (params(message)?, params(message)?);
        let session = self.session_in_terminal(&run.terminal).await;
        self.authorize_plugin_session_report(plugin, &session, &run.run_id)
            .await?;
        self.note_plugin_driver_report(&session);
        let used = ToolUse {
            pull_requests: vec![url],
            ..ToolUse::default()
        };
        if let Some(events) = self.harness_events() {
            events
                .tool(&session, used)
                .await
                .map_err(|err| err.to_string())?;
        }
        Ok(Answer::done())
    }

    async fn take_report(
        self: &Arc<Self>,
        plugin: &Arc<Connection>,
        message: &Message,
        report: Report,
    ) -> Result<Answer, String> {
        let run: Run = params(message)?;
        let session = self.session_in_terminal(&run.terminal).await;
        if self.queue_report_during_launch(plugin, &session, &run.run_id, &report) {
            return Ok(Answer::done());
        }
        self.authorize_plugin_session_report(plugin, &session, &run.run_id)
            .await?;
        let receipt = self.apply_plugin_report(&session, report).await;
        Ok(receipt.map_or_else(Answer::done, Answer::After))
    }

    fn queue_report_during_launch(
        self: &Arc<Self>,
        plugin: &Connection,
        session: &str,
        run: &str,
        report: &Report,
    ) -> bool {
        let Some(monitor) = self.monitors.of(session) else {
            return false;
        };
        let (d, id, replayed) = (Arc::downgrade(self), session.to_string(), report.clone());
        let replay = Box::pin(async move {
            if let Some(d) = d.upgrade() {
                d.replay_plugin_report(&id, replayed).await;
            }
        });
        let mut watch = None;
        let queued = monitor.queue_during_launch(&plugin.name, run, replay, || {
            if matches!(report, Report::State(_)) {
                watch = self.claim_launch_watch(session);
            }
        });
        if let Some(watch) = watch {
            watch.settle_started();
        }
        queued
    }

    async fn replay_plugin_report(self: &Arc<Self>, session: &str, report: Report) {
        if let Some(receipt) = self.apply_plugin_report(session, report).await
            && let Err(err) = receipt(self.life.ctx().clone()).await
        {
            self.logf(&format!("plugin metadata replay: session={session}: {err}"));
        }
    }

    fn note_plugin_driver_report(&self, session: &str) {
        let monitor = self.monitors.of(session);
        if monitor.is_some_and(|monitor| monitor.note_driver_report()) {
            self.logf(&format!("plugin driver silence cleared: session={session}"));
        }
    }

    /// Gives a receipt when the answer has to wait until the daemon has moved the session to another conversation.
    async fn apply_plugin_report(
        self: &Arc<Self>,
        session: &str,
        report: Report,
    ) -> Option<Receipt> {
        self.note_plugin_driver_report(session);
        let monitor: Option<Arc<Monitor>> = self.monitors.of(session);
        let events = self.harness_events();
        let from = Reporter::Session(session.into());
        match report {
            Report::Metadata(report) => {
                let (run, seq) = (&report.run_id, report.seq);
                let noted = match monitor {
                    Some(monitor) => {
                        monitor
                            .report_run_note(run, seq, report.metadata.text())
                            .await
                    }
                    None => false,
                };
                if !noted {
                    self.logf(&format!(
                        "plugin metadata report discarded: session={session} run={run} seq={seq}"
                    ));
                    return None;
                }
                let conversation = report.resume_session_id.trim().to_string();
                if conversation.is_empty() {
                    return None;
                }
                let to = Move {
                    conversation,
                    ..Move::default()
                };
                return events?.moved(&from, to).await;
            }
            Report::TranscriptPath(TranscriptPath { run_id, path }) => {
                let noted = match monitor {
                    Some(monitor) => monitor.report_run_path(&run_id, &path).await,
                    None => false,
                };
                if !noted {
                    self.logf(&format!(
                        "plugin transcript path report discarded: session={session} run={run_id}"
                    ));
                }
            }
            Report::State(report) => {
                let event = TurnEvent {
                    turn: turn_of(&report.state).unwrap_or_default(),
                    epoch: report.run_id,
                    seq: report.seq,
                    restated: report.only_if_unknown,
                    ..TurnEvent::default()
                };
                events?.turn(&from, self.clock.wall(), event).await;
            }
            Report::Title(title) => events?.named(session, &title).await,
            Report::Prompt(text) => {
                let prompt = Prompt {
                    text,
                    live: true,
                    titles: true,
                    ..Prompt::default()
                };
                events?.prompt(&from, self.clock.wall(), prompt).await;
            }
        }
        None
    }

    #[expect(dead_code, reason = "no launch of an agent is converted")]
    /// Keeps the end of a terminal until the launch that started it is done.
    pub async fn queue_exit_during_plugin_launch(
        self: &Arc<Self>,
        session: &str,
        info: &ExitInfo,
    ) -> bool {
        let Some(monitor) = self.monitors.of(session) else {
            return false;
        };
        let mut watch = None;
        let queued = monitor.queue_exit_during_launch(info.clone(), || {
            let run = &info.lifecycle_id;
            self.logf(&format!(
                "deferring plugin PTY exit until launch completes: session={session} run={run}"
            ));
            watch = self.claim_launch_watch(session);
        });
        if queued {
            let exit = self.hold_exit(session, info).await;
            if let Some(watch) = watch {
                watch.settle_exit(exit);
            }
        }
        queued
    }
}
