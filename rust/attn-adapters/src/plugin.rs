mod conversation;
pub mod jsonrpc_peer;
pub mod registration;
pub mod rpc;
pub mod skill_dirs;
#[cfg(test)]
mod values;
mod wire;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::setting::TERMINAL_EXECUTABLE;
use attn_harness::harness::{
    Adapter, AdapterFacts, AssistantWindow, Availability, Command, Conversation, ConversationRef,
    ConversationStore, Ending, HEALTH_HEALTHY, HEALTH_UNHEALTHY, Harness, Health, Host,
    Installation, LaunchConversation, LaunchRequest, Lifetime, Models, Options, Planned,
    PluginDriver, PluginHost, Reason, RecoverPoint, Released, Request, RunEnd, Runs, SessionFacts,
    Signals, StateAuthority, TerminalEvent, no_compaction, no_model_discovery, typed_conversation,
};
use attn_harness::{Error, Named, cause};
use attn_protocol::TranscriptActivityResult;
use attn_rt::cancel::CtxError;
use attn_rt::golang::{duration_string, quote};
use attn_rt::{CancelCtx, gojson};
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::{BoxFuture, ready};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use conversation::PluginConversation;
use wire::{
    LaunchInstructions, OfferedTools, ReportedModels, ResumeAvailableParams, ResumeAvailableResult,
    ResumeConversation, SessionClosedParams, SessionClosedResult, SpawnParams, SpawnResult,
};

const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Full header scans: 91 real files <=125ms; 10,000 synthetic files across two directories <=7.3s.
const RESUME_AVAILABILITY_TIMEOUT: Duration = Duration::from_secs(10);

const RESUME_AVAILABILITY_TIMER: &str = "resume-availability";

const DIRECT: &str = "direct";
const TERMINAL: &str = "terminal";

/// The harnesses that plugins register.
pub struct Source {
    host: Arc<dyn Host>,
    plugins: Arc<dyn PluginHost>,
}

fn declares(driver: &PluginDriver, capability: &str) -> bool {
    driver.capabilities.get(capability) == Some(&true)
}

fn route(driver: &PluginDriver) -> &'static str {
    match declares(driver, "message_delivery") {
        true => DIRECT,
        false => TERMINAL,
    }
}

impl Source {
    pub fn new(host: Arc<dyn Host>, plugins: Arc<dyn PluginHost>) -> Arc<Source> {
        Arc::new(Source { host, plugins })
    }

    pub fn harnesses(self: &Arc<Self>) -> Vec<Harness> {
        let registered = self.plugins.drivers();
        registered
            .iter()
            .map(|driver| self.record(driver))
            .collect()
    }

    pub fn unconnected(self: &Arc<Self>, id: &str) -> Harness {
        self.record(&PluginDriver {
            agent: id.into(),
            ..PluginDriver::default()
        })
    }

    fn record(self: &Arc<Self>, driver: &PluginDriver) -> Harness {
        Harness {
            id: driver.agent.clone(),
            display_name: match driver.display_name.is_empty() {
                true => driver.agent.clone(),
                false => driver.display_name.clone(),
            },
            logo: driver.logo.clone(),
            skill_dirs: driver.skill_dirs.clone(),
            owner: driver.plugin.clone(),
            terminal: Some(Arc::new(self.harness(driver.clone()))),
            ..Harness::default()
        }
    }

    fn harness(self: &Arc<Self>, driver: PluginDriver) -> PluginHarness {
        PluginHarness {
            src: self.clone(),
            driver,
        }
    }

    /// The agent's driver while the plugin that owns the run is connected and still provides it.
    fn owned_driver(&self, agent: &str, owner: &str) -> Option<PluginDriver> {
        let driver = self.plugins.driver(agent)?;
        let owned = driver.plugin == owner && self.plugins.health(owner).connected;
        owned.then_some(driver)
    }

    async fn call<T: DeserializeOwned + Default>(
        &self,
        ctx: &CancelCtx,
        plugin: &str,
        method: &str,
        params: &impl Serialize,
    ) -> Result<T, Error> {
        let params = serde_json::to_value(params)?;
        let answer = self.plugins.call(ctx, plugin, method, params).await?;
        match answer.is_empty() {
            true => Ok(T::default()),
            false => gojson::parse(answer.text().as_bytes()).map_err(|err| {
                format!("decode plugin {} {method} result: {err}", quote(plugin)).into()
            }),
        }
    }
}

struct PluginHarness {
    src: Arc<Source>,
    driver: PluginDriver,
}

fn signals(driver: &PluginDriver) -> Signals {
    let reports_state = declares(driver, "state_reporting");
    Signals {
        heartbeat: Duration::from_millis(500),
        reviewer_dwell: Duration::from_mins(1),
        reports_tools: declares(driver, "pull_request_reporting"),
        stops_readable: true,
        stops_classified: true,
        state_authority: match reports_state {
            true => StateAuthority::ByHarness,
            false => StateAuthority::ByResolver,
        },
        launches_working: !driver.plugin.is_empty() && !reports_state,
        ..Signals::default()
    }
}

fn explicit_executable(req: &LaunchRequest) -> String {
    match req.unattended.is_zero() {
        true => req.executable.clone(),
        false => req.unattended.executable.clone(),
    }
}

impl PluginHarness {
    async fn launch_command(&self, req: LaunchRequest) -> Result<Command, Error> {
        let agent = quote(&self.driver.agent);
        let host = &self.src.host;
        let driver = self.src.plugins.driver(&self.driver.agent);
        let driver =
            driver.ok_or_else(|| format!("agent {agent} is not available on this machine"))?;
        if driver.plugin != req.owner {
            let (here, planned) = (quote(&driver.plugin), quote(&req.owner));
            let agent = quote(&driver.agent);
            let refusal = format!("agent {agent} here is provided by plugin {here}, not {planned}");
            return Err(refusal.into());
        }
        let resumes = declares(&driver, "resume");
        let mut params = SpawnParams {
            executable: explicit_executable(&req),
            agent: driver.agent.clone(),
            terminal: req.terminal.clone(),
            run_id: req.lifecycle,
            cwd: req.dir,
            label: req.label,
            yolo: req.options.yolo,
            model: req.options.model.into(),
            effort: req.options.effort,
            initial_prompt: req.initial_prompt,
            metadata: req.note,
            resume_session_id: req.conversation.trim().into(),
            ..SpawnParams::default()
        };
        if params.executable.is_empty() {
            let setting = TERMINAL_EXECUTABLE.named(&driver.agent);
            params.executable = host.setting(&setting).await.trim().into();
        }
        if declares(&driver, "agent_tools") {
            let offered = host.terminal_tools(req.terminal.as_str()).await;
            params.agent_tools = offered.map(|tools| OfferedTools {
                url: tools.url,
                credential: tools.credential,
                description: tools.description,
            });
        }
        let (owner, run) = (&driver.plugin, &params.run_id);
        let sessions = host.sessions();
        sessions
            .begin_launch(req.session.as_str(), owner, run, route(&driver))
            .await;
        if declares(&driver, "launch_instructions") {
            let mut guidance = req.guidance;
            guidance.agent_tools = params.agent_tools.is_some();
            params.instructions = Some(LaunchInstructions {
                kind: "agent",
                content: guidance.instructions(),
                profile_id: req.profile,
            });
        }
        let resume = req.reason == Reason::Reload || req.reason == Reason::Resume && resumes;
        let result = self.spawn(&driver, params, resume).await?;
        let argv = result.argv.into_iter().map(Option::unwrap_or_default);
        Ok(Command {
            env: command_env(result.env)?,
            argv: argv.collect(),
            dir: result.cwd.trim().into(),
            ..Command::default()
        })
    }

    async fn spawn(
        &self,
        driver: &PluginDriver,
        mut params: SpawnParams,
        resume: bool,
    ) -> Result<SpawnResult, Error> {
        let asked = Request {
            yolo: params.yolo,
            model: !params.model.is_empty(),
            effort: !params.effort.is_empty(),
            ..Request::default()
        };
        let facts = self.src.harness(driver.clone()).facts();
        self.src.record(driver).accept(&facts, &asked)?;
        let agent = quote(&driver.agent);
        if !declares(driver, "resume") {
            if resume {
                return Err(format!("agent {agent} does not support resume").into());
            }
            let conversation = &params.resume_session_id;
            if !conversation.is_empty() {
                return Err(format!("agent {agent} cannot pick up conversation {conversation}: its driver does not support resume").into());
            }
        }
        let method = match resume {
            true => "driver.resume",
            false => {
                params.resume_session_id.clear();
                "driver.spawn"
            }
        };
        let (ctx, _within_the_limit) = CancelCtx::background().with_timeout(CALL_TIMEOUT);
        let called = self.src.call(&ctx, &driver.plugin, method, &params);
        let result: SpawnResult = called.await?;
        let program = result.argv.first().and_then(Option::as_deref);
        if program.is_none_or(|program| program.trim().is_empty()) {
            let plugin = quote(&driver.plugin);
            return Err(format!("plugin {plugin} returned an empty argv").into());
        }
        Ok(result)
    }

    async fn offered_models(&self, ctx: &CancelCtx) -> Result<Models, Error> {
        let agent = &self.driver.agent;
        if self.driver.plugin.is_empty() {
            return Err(format!("harness {} is not available", quote(agent)).into());
        }
        if !declares(&self.driver, "model_discovery") {
            return Ok(no_model_discovery());
        }
        let params = BTreeMap::from([("agent", agent)]);
        let plugin = &self.driver.plugin;
        let called = self.src.call(ctx, plugin, "driver.models", &params);
        let mut answered: Value = called.await?;
        name_tiers(&mut answered);
        let reported: ReportedModels = serde_json::from_value(answered)?;
        let models = reported.models.into_iter().map(Option::unwrap_or_default);
        Ok(Models {
            list: models.collect(),
            detail: reported.detail,
        })
    }
}

/// Released plugins say `family` for what is now `tier_name`.
fn name_tiers(answered: &mut Value) {
    let models = answered.get_mut("models").and_then(Value::as_array_mut);
    for model in models
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        if let Some(family) = model.remove("family") {
            model.entry("tier_name").or_insert(family);
        }
    }
}

fn command_env(values: BTreeMap<String, Option<String>>) -> Result<Vec<String>, String> {
    let entry = |(key, value): (String, Option<String>)| {
        let value = value.unwrap_or_default();
        if key.trim().is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
            let key = quote(&key);
            return Err(format!(
                "plugin driver returned invalid environment key {key}"
            ));
        }
        Ok(format!("{key}={value}"))
    };
    values.into_iter().map(entry).collect()
}

impl Adapter for PluginHarness {
    fn facts(&self) -> AdapterFacts {
        let declared = |capability| declares(&self.driver, capability);
        AdapterFacts {
            options: Options {
                resume: declared("resume"),
                yolo: declared("yolo"),
                initial_prompt: declared("initial_prompt"),
                launch_instructions: declared("launch_instructions"),
                model_pin: declared("model_pin"),
                effort_pin: declared("effort_pin"),
                model_efforts: declared("model_efforts"),
                ..Options::default()
            },
            signals: signals(&self.driver),
            model_discovery: declared("model_discovery"),
            agent_tools: declared("agent_tools"),
            ..AdapterFacts::default()
        }
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        let plugin = &self.driver.plugin;
        let health = self.src.plugins.health(plugin);
        let (installation, reason) = match &health.status[..] {
            _ if !health.connected => (
                Installation::Missing,
                format!("plugin {plugin} is not connected"),
            ),
            HEALTH_HEALTHY => (Installation::Installed, health.detail),
            HEALTH_UNHEALTHY => (Installation::Missing, health.detail),
            _ => (Installation::Unknown, health.detail),
        };
        Box::pin(ready(Health {
            installation,
            offered: true,
            executable: String::new(),
            reason,
        }))
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(self.offered_models(ctx))
    }

    fn plan(&self, req: &LaunchRequest) -> Result<Planned, Error> {
        if req.reason == Reason::Reload && !declares(&self.driver, "resume") {
            let agent = quote(&self.driver.agent);
            let refusal = format!("agent {agent} requires the resume capability to reload");
            return Err(refusal.into());
        }
        Ok(Planned {
            lifetime: Lifetime::InTerminal,
            conversation: LaunchConversation::Unchanged,
        })
    }

    fn launch<'a>(
        &'a self,
        _: &'a CancelCtx,
        req: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        Box::pin(self.launch_command(req))
    }

    fn conversation(&self, session: &SessionFacts) -> Box<dyn Conversation> {
        if session.run.is_empty() || session.route == TERMINAL {
            return typed_conversation(Some(no_compaction(&session.harness)));
        }
        Box::new(PluginConversation {
            src: self.src.clone(),
            facts: session.clone(),
            driver: self.src.owned_driver(&session.harness, &session.run_owner),
        })
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, _: Ending) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn terminal<'a>(&'a self, _: &'a str, _: TerminalEvent) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ready(Ok(())))
    }

    fn recover<'a>(&'a self, _: &'a CancelCtx, _: RecoverPoint) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn setting_changed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn released<'a>(&'a self, _: &'a str, _: Released) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(ready(()))
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::new(PluginConversations {
            src: self.src.clone(),
            plugin: self.driver.plugin.clone(),
        })
    }

    fn runs(&self) -> Option<&dyn Runs> {
        Some(self)
    }
}

impl Runs for PluginHarness {
    fn run_ended(&self, end: RunEnd) -> BoxFuture<'_, ()> {
        let (host, src) = (&self.src.host, self.src.clone());
        let (plugin, terminal, run) = (end.owner, end.terminal, end.run);
        let of = format!("plugin={plugin} session={terminal} run={run}");
        if !self.src.plugins.health(&plugin).connected {
            host.logf(&format!(
                "plugin session close notification dropped: {of} owner disconnected"
            ));
            return Box::pin(ready(()));
        }
        let params = SessionClosedParams {
            terminal,
            run_id: run,
            reason: end.reason.as_str().trim().into(),
            exit_code: end.exit_code,
            signal: end.signal.trim().into(),
        };
        host.life().go("notifyPluginSessionClosed", async move {
            let (ctx, _within_the_limit) = CancelCtx::background().with_timeout(CALL_TIMEOUT);
            let called = src.call(&ctx, &plugin, "driver.session_closed", &params);
            let told: Result<SessionClosedResult, Error> = called.await;
            src.host.logf(&match told {
                Err(err) => format!("plugin session close notification failed: {of} err={err}"),
                Ok(_) => format!(
                    "plugin session close notified: {of} reason={}",
                    params.reason
                ),
            });
        });
        Box::pin(ready(()))
    }

    fn route(&self, session: &SessionFacts) -> Option<String> {
        let owned = self.src.owned_driver(&session.harness, &session.run_owner);
        owned.map(|driver| route(&driver).into())
    }
}

struct PluginConversations {
    src: Arc<Source>,
    plugin: String,
}

fn refused(reason: String) -> Availability {
    Availability {
        reason,
        ..Availability::default()
    }
}

impl PluginConversations {
    /// None for a conversation whose driver has to be asked.
    fn known(&self, of: &ConversationRef) -> Option<Availability> {
        let agent = quote(&of.harness);
        let Some(driver) = self.src.plugins.driver(&of.harness) else {
            return Some(refused(format!(
                "agent {agent} is not installed here, so its conversation cannot be resumed"
            )));
        };
        if !declares(&driver, "resume") {
            let id = &of.id;
            return Some(refused(format!(
                "agent {agent} does not resume conversations, so conversation {id} cannot be picked up"
            )));
        }
        let ask = !of.dir_missing.is_missing() && declares(&driver, "resume_availability");
        (!ask).then(|| Availability {
            resumable: true,
            ..Availability::default()
        })
    }

    async fn ask(&self, refs: &[&ConversationRef]) -> Vec<Availability> {
        let asked = refs.iter().map(|of| ResumeConversation {
            agent: of.harness.clone(),
            cwd: of.dir.clone(),
            resume_session_id: of.id.clone(),
        });
        let asked: Vec<ResumeConversation> = asked.collect();
        let clock = self.src.host.clock();
        let (name, limit) = (RESUME_AVAILABILITY_TIMER, RESUME_AVAILABILITY_TIMEOUT);
        let (ctx, _within_the_limit) = clock.with_timeout(&CancelCtx::background(), name, limit);
        let params = ResumeAvailableParams {
            conversations: &asked,
        };
        let method = "driver.resume_available";
        let called = self.src.call(&ctx, &self.plugin, method, &params);
        let answered: Result<ResumeAvailableResult, Error> = called.await;
        let (reported, failure) = match answered {
            Ok(result) => (reported(result), None),
            Err(err) => (HashMap::new(), Some(unanswered(&err))),
        };
        let answer = |conversation: &ResumeConversation| {
            let (id, agent) = (&conversation.resume_session_id, &conversation.agent);
            if let Some(why) = &failure {
                return Availability {
                    check_failed: true,
                    ..refused(format!(
                        "cannot check conversation {id} in {agent}'s storage: {why}"
                    ))
                };
            }
            let Some(answer) = reported.get(conversation) else {
                let dir = &conversation.cwd;
                return refused(format!(
                    "driver {agent} omitted resume availability for conversation {id} in {dir}"
                ));
            };
            let mut answer = answer.clone();
            if !answer.resumable && answer.reason.trim().is_empty() {
                answer.reason = format!("conversation {id} is no longer in {agent}'s storage");
            }
            answer
        };
        asked.iter().map(answer).collect()
    }
}

fn unanswered(err: &Error) -> String {
    let limit = duration_string(RESUME_AVAILABILITY_TIMEOUT);
    match cause::<CtxError>(&**err) {
        Some(CtxError::DeadlineExceeded) => {
            format!("resume_availability_timeout={limit} exceeded; the driver did not answer")
        }
        _ => err.to_string(),
    }
}

fn reported(result: ResumeAvailableResult) -> HashMap<ResumeConversation, Availability> {
    let answers = result.availability.into_iter().map(|answer| {
        let conversation = ResumeConversation {
            agent: answer.agent,
            cwd: answer.cwd,
            resume_session_id: answer.resume_session_id,
        };
        let availability = Availability {
            resumable: answer.available,
            ..refused(answer.reason)
        };
        (conversation, availability)
    });
    answers.collect()
}

impl ConversationStore for PluginConversations {
    fn check<'a>(
        &'a self,
        _: &'a CancelCtx,
        refs: &'a [ConversationRef],
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        Box::pin(async move {
            let mut availability = HashMap::with_capacity(refs.len());
            let mut asked = Vec::new();
            for of in refs {
                match self.known(of) {
                    Some(known) => {
                        availability.insert(of.clone(), known);
                    }
                    None => asked.push(of),
                }
            }
            if !asked.is_empty() {
                let answers = self.ask(&asked).await;
                availability.extend(asked.into_iter().cloned().zip(answers));
            }
            availability
        })
    }

    fn prepare<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(ready(Ok(true)))
    }

    fn admit<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ready(Ok(())))
    }

    fn page<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        self.src.host.files().page(ctx, conversation, options)
    }

    fn last_reply<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        max: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        self.src.host.files().last_reply(ctx, conversation, max)
    }

    fn window<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        self.src.host.files().window(ctx, conversation)
    }

    fn activity<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        kind: &'a str,
        cursor: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        let files = self.src.host.files();
        files.activity(ctx, conversation, kind, cursor)
    }

    fn version<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(ready(String::new()))
    }

    fn locate<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(ready(conversation.path.clone()))
    }

    fn id_from_path(&self, _: &str) -> String {
        String::new()
    }
}
