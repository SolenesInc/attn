use std::collections::BTreeMap;
use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{
    self, Add, Applied, Change, CompactTrigger, Data, End, Entry, Failure, FailureKind, Input,
    InputChange, InputState, Kind as EntryKind, Move, NoticeEvent, Outcome, STOP_UNSENT,
    SessionRef, SlashCommand, Wait, given_back,
};
use attn_harness::harness::BotTold;
use attn_network::acp::{
    self, AvailableCommandsUpdate, CATEGORY_MODE, CATEGORY_MODEL, CATEGORY_THOUGHT_LEVEL,
    CODE_AUTH_REQUIRED, CancelParams, ConfigOption, ContentBlock, ContentChunk, Decoded, EnvVar,
    HttpHeader, InitializeResult, LoadSessionParams, LoadSessionResult, METHOD_INITIALIZE,
    METHOD_QUOTA_STATUS, METHOD_QUOTA_STATUS_UPDATE, METHOD_REQUEST_PERMISSION,
    METHOD_SESSION_CANCEL, METHOD_SESSION_LOAD, METHOD_SESSION_NEW, METHOD_SESSION_PROMPT,
    METHOD_SESSION_RESUME, METHOD_SESSION_STEERING, METHOD_SESSION_UPDATE,
    METHOD_SET_CONFIG_OPTION, McpCapabilities, McpServer, Message, NewSessionParams,
    NewSessionResult, NoResult, PromptCapabilities, PromptParams, PromptResult,
    RequestPermissionParams, STEERING_INJECTED, STEERING_PROMPT_REQUIRED, STOP_CANCELLED,
    STOP_END_TURN, SYSTEM_PROMPT_APPEND, SessionCapabilities, SessionNotification,
    SetConfigOptionParams, SetConfigOptionResult, SteeringIdle, SteeringMeta, SteeringParams,
    SteeringResult, SystemPrompt, UPDATE_AGENT_MESSAGE_CHUNK, UPDATE_AGENT_THOUGHT_CHUNK,
    UsageUpdate,
};
use attn_rt::gojson::{self, is_default};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, golang, pausepoint};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::beside::{Answering, PROMPT_BESIDE, wrote_none};
use super::compaction::{client_capabilities, initialize};
use super::install::Agents;
use super::model::Config;
use crate::chat::{
    self, Asked, Block, COMPACT_COMMAND, Chat, Compaction, Convergence, Drift, Exit, Got,
    McpServer as Server, Offered, Program, PumpOptions, Pumping, Reach, Received, ReconcilePlan,
    Spawn, Spawning, Step, Tail, TailOptions, Tools, Turn, Watching, Words, call_id, end_id,
    entry_of, input_of, is_open, not_started, pump,
};
use crate::{approval, points};

const SETUP_METHODS: [&str; 4] = [
    METHOD_INITIALIZE,
    METHOD_SESSION_NEW,
    METHOD_SESSION_RESUME,
    METHOD_SESSION_LOAD,
];

const METHOD_NOT_FOUND: i64 = -32601;
pub(super) const INVALID_PARAMS: i64 = -32602;

pub(super) struct Handler {
    pub(super) chat: Arc<Chat>,
    program: Program,
    /// The agent of the newest step, empty before the first.
    pub(super) agent: String,
    pub(super) tail: Tail,
    pub(super) turn: Turn,
    /// What the agent of the journal said it can do, and the journal's host.
    caps: AgentState,
    caps_journal: String,
    /// The id of the message whose text came last.
    message: String,
    pub(super) usage: Option<UsageUpdate>,
    steer_refused: bool,
    run_spoke: bool,
    /// What the agent says of itself as its first message, which is no part of a run.
    startup: String,
    /// The session that the agent made and that attn then opens again.
    created: String,
    pub(super) seen: Seen,
    /// The message of the agent that the run had last.
    pub(super) run_message: String,
    pub(super) answering: Answering,
}

/// What the entries say of the size of the agent's context.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Seen {
    pub(super) awaiting_size: bool,
    pub(super) last_used: i64,
}

/// What an agent said it can do, and what it was started with.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AgentState {
    load_session: bool,
    prompt_capabilities: PromptCapabilities,
    mcp_capabilities: McpCapabilities,
    session_capabilities: SessionCapabilities,
    #[serde(skip_serializing_if = "is_default")]
    steering: bool,
    #[serde(skip_serializing_if = "is_default")]
    awaiting_start_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    launched: Option<Launched>,
}

/// What the agent's process was started with. It has no version of the instructions when it took none then.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Launched {
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions_version: Option<i64>,
    tools_hash: String,
}

/// What a session is opened with, kept on the wait for its answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct OpenedWith {
    #[serde(skip_serializing_if = "is_default")]
    instructed: bool,
    #[serde(skip_serializing_if = "is_default")]
    instructions_in_session: bool,
    #[serde(skip_serializing_if = "is_default")]
    instructions_version: i64,
    #[serde(skip_serializing_if = "is_default")]
    tools_hash: String,
}

struct Watch<'a> {
    agent: &'a str,
    seen: &'a mut Seen,
    size_known: bool,
}

impl Watching for Watch<'_> {
    fn loads_on(&mut self, entry: &Entry) -> bool {
        if self.size_known {
            return false;
        }
        let used = match &*entry.data {
            Data::End(end) => end.context.map(|context| context.used),
            Data::Notice(notice) if notice.event == NoticeEvent::COMPACTED => {
                notice.compaction.as_ref().map(|of| of.after)
            }
            _ => None,
        };
        if let Some(used) = used {
            (self.seen.last_used, self.size_known) = (used, true);
        }
        !self.size_known
    }

    fn observed(&mut self, entry: &Entry, advanced: bool, turn: &mut Turn) {
        if let Data::Call(call) = &*entry.data
            && !self.agent.is_empty()
            && entry.id.starts_with(&call_id(self.agent, ""))
            && turn.open
            && is_approval(call, chatlog::ApprovalState::REFUSED)
        {
            turn.refused = true;
        }
        if let Some(compaction) = Compaction::recover(self.agent, entry) {
            let compacted = *compaction.event() == NoticeEvent::COMPACTED;
            let after = compaction.of().after;
            self.seen.awaiting_size = compacted && after == 0;
            if compacted {
                self.seen.last_used = after;
            }
        }
        if !advanced {
            return;
        }
        match &*entry.data {
            Data::User(_) | Data::Attn(_) => self.seen.awaiting_size = false,
            Data::End(end) => {
                if let Some(context) = end.context {
                    self.seen.last_used = context.used;
                }
            }
            _ => {}
        }
    }
}

fn is_approval(call: &chatlog::Call, state: chatlog::ApprovalState) -> bool {
    let approval = call.approval.as_ref();
    approval.is_some_and(|approval| approval.state == state)
}

fn or<'a>(text: &'a str, other: &'a str) -> &'a str {
    if text.is_empty() { other } else { text }
}

impl Handler {
    pub(super) fn new(chat: Arc<Chat>, program: Program) -> Handler {
        Handler {
            chat,
            program,
            agent: String::new(),
            tail: Tail::default(),
            turn: Turn::default(),
            caps: AgentState::default(),
            caps_journal: String::new(),
            message: String::new(),
            usage: None,
            steer_refused: false,
            run_spoke: false,
            startup: String::new(),
            created: String::new(),
            seen: Seen::default(),
            run_message: String::new(),
            answering: Answering::default(),
        }
    }

    pub(super) fn agents(&self) -> Agents<'_> {
        Agents {
            chats: self.chat.harness(),
            program: &self.program,
        }
    }

    async fn start(&self, spawning: Spawning) -> Result<Spawn, Error> {
        let (agents, chat) = (self.agents(), &self.chat);
        let def = chat.harness().def();
        let executable = agents.executable().await?;
        let desired = spawning.desired;
        let tools = chat.tools().await;
        let in_attn = agents.in_attn(chat.id()).await;
        let mut spawn = Spawn {
            env: agents.env(&executable, in_attn, tools.attn.as_ref()).await,
            dir: spawning.dir,
            ..Spawn::default()
        };
        spawn.argv = vec![executable];
        spawn
            .argv
            .extend(def.args.iter().map(|arg| arg.to_string()));
        let mut launched = Launched {
            instructions_version: None,
            tools_hash: desired.tools_hash,
        };
        if let Some(attn) = tools.attn.as_ref().filter(|_| !def.pi_command.is_empty()) {
            let sessions = chat.host().sessions();
            let map = &tools.launch_map;
            let (text, version) = sessions.instructions(chat.id(), true, map).await;
            spawn.env = agents.with_pi_extension(&spawn.env, attn, &text).await?;
            launched.instructions_version = Some(version);
        }
        let state = AgentState {
            launched: Some(launched),
            ..AgentState::default()
        };
        spawn.state = Some(golang::json(&state)?.into_bytes());
        Ok(spawn)
    }

    async fn is_working(&self) -> Result<bool, Error> {
        let waiting = self.chat.log().waiting().await?;
        Ok(waiting
            .iter()
            .any(|wait| wait.method == METHOD_SESSION_PROMPT))
    }

    async fn takes_words(&mut self) -> Result<bool, Error> {
        let head = self.chat.log().head().await?;
        self.load_caps(&head.journal.host).await?;
        Ok(self.takes_steers() && self.is_working().await?)
    }

    fn takes_steers(&self) -> bool {
        self.caps.steering || self.chat.harness().def().steers_by_prompt
    }

    async fn load_caps(&mut self, journal: &str) -> Result<(), Error> {
        if journal.is_empty() || self.caps_journal == journal {
            return Ok(());
        }
        let raw = self.chat.log().state().await?;
        self.caps = gojson::read(&raw).unwrap_or_default();
        self.caps_journal = journal.into();
        Ok(())
    }

    async fn sync(&mut self, position: i64) -> Result<(), Error> {
        let opts = TailOptions {
            open_on_output: true,
            load_running_calls: true,
            ..TailOptions::default()
        };
        let mut watch = Watch {
            agent: &self.agent,
            seen: &mut self.seen,
            size_known: false,
        };
        let (chat, turn) = (&self.chat, &mut self.turn);
        let agent = &self.agent;
        self.tail
            .sync(chat, agent, position, turn, opts, &mut watch)
            .await
    }

    async fn read(&mut self, st: &mut Step) -> Result<(), Error> {
        self.agent.clone_from(&st.agent.id);
        let ctx = self.chat.host().life().ctx().clone();
        self.load_caps(&st.head.journal.host).await?;
        self.sync(st.head.position).await?;
        let (mut fx, received) = Fx::new(self, st);
        fx.reopen_compact_run();
        let has_exit = received.iter().any(|got| got.exited().is_some());
        let begins = fx.st.head.journal.offset == 0;
        if !has_exit && begins && fx.waiting(&[METHOD_INITIALIZE]).is_none() {
            let params = initialize(client_capabilities());
            fx.call(METHOD_INITIALIZE, &params, "")?;
        }
        for got in received {
            if got.exited().is_none() && !fx.h.turn.can_open(fx.st) {
                continue;
            }
            fx.take(got).await?;
        }
        fx.mark_end().await;
        if fx.exited {
            fx.waits.clear();
            approval::drop_all(&mut fx).await;
            fx.failed()?;
            fx.st.set_background(Vec::new());
        } else {
            approval::answer(&mut fx).await;
            fx.failed()?;
            fx.pump(&ctx).await?;
            fx.ask_beside().await?;
            let idle = fx.is_set_up()
                && !fx.h.caps.awaiting_start_mode
                && !fx.answers_beside()
                && !fx.h.turn.open
                && fx.stored.is_empty()
                && fx.st.holds().is_empty()
                && !fx.h.tail.has_active_background(&fx.h.agent);
            fx.st.idle(idle);
            let background = fx.h.tail.background_tasks(&fx.h.agent, fx.h.turn.open);
            fx.st.set_background(background);
        }
        let asked = fx.has_to_answer();
        fx.st.has_asked(asked);
        let running = fx.h.turn.open || fx.waiting(&[METHOD_SESSION_PROMPT]).is_some();
        let (exited, stored) = (fx.exited, std::mem::take(&mut fx.stored));
        self.turn
            .report_activity(st, running, exited, false, &stored)
            .await;
        st.compacting(is_open(self.tail.compaction()));
        Ok(())
    }

    fn takes_instructions_in_session(&self) -> bool {
        let def = self.chat.harness().def();
        self.caps.session_capabilities.system_prompt.is_some() || !def.instructions_meta.is_empty()
    }

    pub(super) fn reloads_at_compaction(&self) -> bool {
        self.chat.harness().def().reloads_at_compaction && self.takes_instructions_in_session()
    }

    fn reopens(&self) -> bool {
        self.caps.session_capabilities.resume.is_some() || self.caps.load_session
    }

    /// Whether the agent takes instructions only as it opens a session again, and not as it makes one.
    fn instructs_by_reopening(&self) -> bool {
        self.caps.session_capabilities.system_prompt.is_none()
            && !self.chat.harness().def().instructions_meta.is_empty()
            && self.reopens()
    }

    async fn instructions(&self, tools: &Tools) -> (String, i64) {
        let sessions = self.chat.host().sessions();
        let has_attn = tools.attn.is_some();
        sessions
            .instructions(self.chat.id(), has_attn, &tools.launch_map)
            .await
    }

    pub(super) async fn cwd(&self) -> String {
        let session = self.chat.host().sessions().get(self.chat.id()).await;
        session
            .map(|session| session.directory.into_unverified_string())
            .unwrap_or_default()
    }

    fn servers(&self, tools: Tools) -> Vec<McpServer> {
        let in_env = self.chat.harness().def().attn_server_in_env;
        let attn = tools.attn.filter(|_| !in_env).map(|attn| McpServer {
            kind: "http".into(),
            name: attn.name,
            url: attn.url,
            headers: vec![HttpHeader {
                name: "Authorization".into(),
                value: format!("Bearer {}", attn.credential),
            }],
            ..McpServer::default()
        });
        let plugins = tools.plugins.into_iter().map(plugin_server);
        attn.into_iter().chain(plugins).collect()
    }

    async fn written(
        &self,
        text: &str,
        pictures: &[attn_protocol::ChatPicture],
    ) -> Result<Vec<ContentBlock>, Error> {
        let log = self.chat.log();
        if !self.caps.prompt_capabilities.image {
            return Ok(vec![ContentBlock::text(&chat::written(
                log, text, pictures,
            ))]);
        }
        let blocks = chat::blocks(log, text, pictures).await?.into_iter();
        let blocks = blocks.map(|block| match block {
            Block::Text(text) => ContentBlock::text(&text),
            Block::Picture { media_type, data } => ContentBlock::image(&media_type, &data),
        });
        Ok(blocks.collect())
    }

    pub(super) fn forget_early_refusal(&mut self) {
        if !self.run_spoke {
            (self.steer_refused, self.run_spoke) = (false, true);
        }
    }

    /// Whether the text is the one that the agent says of itself as it starts.
    fn is_startup_notice(&mut self, kind: &str, chunk: &ContentChunk) -> bool {
        let content = &chunk.content;
        let is_notice = !self.startup.is_empty()
            && kind == UPDATE_AGENT_MESSAGE_CHUNK
            && content.kind == "text"
            && content.text == self.startup;
        if is_notice {
            self.startup.clear();
        }
        is_notice
    }
}

fn plugin_server(server: Server) -> McpServer {
    let name = server.name;
    match server.reach {
        Reach::Url {
            url,
            expanded_headers,
            ..
        } => {
            let headers = expanded_headers.into_iter();
            McpServer {
                kind: "http".into(),
                name,
                url,
                headers: headers
                    .map(|(name, value)| HttpHeader { name, value })
                    .collect(),
                ..McpServer::default()
            }
        }
        Reach::Command {
            command,
            args,
            expanded_env,
            ..
        } => {
            let env = expanded_env.into_iter();
            McpServer {
                name,
                command,
                args,
                env: env.map(|(name, value)| EnvVar { name, value }).collect(),
                ..McpServer::default()
            }
        }
    }
}

impl chat::Mapper for Handler {
    fn spawn<'a>(
        &'a mut self,
        _: &'a CancelCtx,
        spawning: Spawning,
    ) -> BoxFuture<'a, Result<Spawn, Error>> {
        Box::pin(self.start(spawning))
    }

    fn step<'a>(&'a mut self, st: &'a mut Step) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.read(st))
    }

    fn working<'a>(&'a mut self, _: &'a CancelCtx) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(self.is_working())
    }

    fn steers<'a>(&'a mut self, _: &'a CancelCtx) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(self.takes_words())
    }

    fn offered(&self, agent_config: &str) -> Offered {
        let config = Config::of(agent_config);
        Offered {
            current: config.current(CATEGORY_MODEL),
            models: config.values(CATEGORY_MODEL),
        }
    }

    fn keep<'a>(
        &'a mut self,
        _: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionRef>, Error>> {
        Box::pin(self.keep_turns(session))
    }

    fn cut<'a>(
        &'a mut self,
        ctx: &'a CancelCtx,
        session: &'a str,
        at: &'a str,
        again: bool,
    ) -> BoxFuture<'a, Result<SessionRef, Error>> {
        Box::pin(self.cut_turns(ctx, session, at, again))
    }

    fn restore<'a>(
        &'a mut self,
        _: &'a CancelCtx,
        kept: SessionRef,
        again: bool,
    ) -> BoxFuture<'a, Result<SessionRef, Error>> {
        Box::pin(self.restore_turns(kept, again))
    }
}

/// One step of the chat, with what it sends and changes.
pub(super) struct Fx<'a> {
    pub(super) h: &'a mut Handler,
    pub(super) st: &'a mut Step,
    pub(super) stored: Vec<Input>,
    /// The calls that the agent has not answered, by their numbers.
    waits: BTreeMap<i64, Wait>,
    pub(super) session: String,
    config: Config,
    exited: bool,
    last_end: i64,
    last_at: i64,
    /// The end of the run that ended last in this step.
    pub(super) ended: String,
    notes: usize,
    pub(super) failed: Option<Error>,
}

impl<'a> Fx<'a> {
    fn new(h: &'a mut Handler, st: &'a mut Step) -> (Fx<'a>, Vec<Received>) {
        let waiting = st.waiting.iter().map(|wait| (wait.rpc, wait.clone()));
        let waits: BTreeMap<i64, Wait> = waiting.collect();
        let received = std::mem::take(&mut st.got);
        let fx = Fx {
            stored: st.stored.clone(),
            waits,
            session: st.head.agent_session.clone(),
            config: Config::of(&st.head.agent_config),
            exited: false,
            last_end: st.head.journal.offset,
            last_at: 0,
            ended: String::new(),
            notes: 0,
            failed: None,
            h,
            st,
        };
        (fx, received)
    }

    pub(super) fn failed(&mut self) -> Result<(), Error> {
        self.failed.take().map_or(Ok(()), Err)
    }

    /// Opens the run of a /compact again whose prompt the agent has not answered.
    fn reopen_compact_run(&mut self) {
        let is_prompted = self.waiting(&[METHOD_SESSION_PROMPT]).is_some();
        let turn = &mut self.h.turn;
        let newest = self.h.tail.compaction();
        if let Some(compaction) = newest.filter(|_| !turn.open && is_prompted) {
            turn.reopen();
            let trigger = compaction.of().trigger;
            turn.compact = match trigger.is_empty() {
                true => CompactTrigger::REQUEST,
                false => trigger,
            };
            turn.compact_input = input_of(newest).into();
            turn.reported_compaction = !is_open(newest);
        }
    }

    pub(super) fn call(
        &mut self,
        method: &str,
        params: &impl Serialize,
        input: &str,
    ) -> Result<(), Error> {
        self.call_as(method, method, params, input)
    }

    /// Calls the method, and waits for its answer under another name.
    pub(super) fn call_as(
        &mut self,
        name: &str,
        method: &str,
        params: &impl Serialize,
        input: &str,
    ) -> Result<(), Error> {
        let rpc = self.st.next_seq();
        self.st.send(acp::request(rpc, method, params)?);
        let wait = Wait {
            rpc,
            method: name.into(),
            input: input.into(),
        };
        self.st.wait_for(wait.clone());
        self.waits.insert(rpc, wait);
        Ok(())
    }

    fn reply_error(&mut self, id: &acp::Id, code: i64, message: &str) -> Result<(), Error> {
        self.st.send(acp::error_reply(id, code, message)?);
        Ok(())
    }

    pub(super) fn reply(&mut self, id: &acp::Id, value: &impl Serialize) -> Result<(), Error> {
        self.st.send(acp::result(id, value)?);
        Ok(())
    }

    fn set_config(&mut self, options: Vec<ConfigOption>) {
        if options.is_empty() {
            return;
        }
        if let Ok(raw) = golang::json(&options) {
            self.config = Config(options);
            self.st.set_agent_config(raw);
        }
    }

    /// The newest call of one of the methods that the agent has not answered.
    pub(super) fn waiting(&self, methods: &[&str]) -> Option<&Wait> {
        let mut newest_first = self.waits.values().rev();
        newest_first.find(|wait| methods.contains(&&wait.method[..]))
    }

    /// What the agent answers without a model. In a run it can keep an option for the end of that.
    fn has_to_answer(&self) -> Option<Asked> {
        if self.exited {
            return None;
        }
        let run = self.waiting(&[METHOD_SESSION_PROMPT]);
        let setting = || {
            self.waiting(&[METHOD_SET_CONFIG_OPTION])
                .filter(|_| run.is_none())
        };
        let opening = self.waiting(&SETUP_METHODS);
        let opening = opening.map(|wait| Asked::to_open(&wait.method, wait.rpc));
        let set = || setting().map(|wait| Asked::new(&wait.method, wait.rpc));
        let stop = run.filter(|_| self.h.turn.cancelled);
        let stop = stop.map(|run| Asked::to_stop(run.rpc));
        opening.or_else(set).or(stop)
    }

    fn steering(&self) -> Vec<String> {
        let steers = self.waits.values();
        let steers = steers.filter(|wait| wait.method == METHOD_SESSION_STEERING);
        steers.map(|wait| wait.input.clone()).collect()
    }

    pub(super) fn is_set_up(&self) -> bool {
        !self.session.is_empty() && self.waiting(&SETUP_METHODS).is_none()
    }

    fn supports_effort(&self) -> bool {
        self.h.chat.harness().facts().options.effort_pin
    }

    fn model(&self) -> chatlog::Model {
        let harness = self.h.chat.harness();
        let mut model = self.config.model(harness.id());
        if !self.supports_effort() {
            model.effort.clear();
        }
        model
    }

    fn waiting_mode(&self) -> bool {
        self.waits.values().any(|w| {
            w.method == METHOD_SET_CONFIG_OPTION
                && w.input.starts_with(&format!("{CATEGORY_MODE}/"))
        })
    }

    fn settle_model(
        &mut self,
        model: &str,
        effort: &str,
        notice: Option<Add>,
        failed: Option<(i64, String)>,
    ) {
        let harness = self.h.chat.harness().id();
        self.st.settle_model(harness, model, effort, notice, failed);
    }

    fn model_notice(&mut self, at: i64, model: chatlog::Model, text: String) -> Option<Add> {
        self.notes += 1;
        let (agent, position) = (&self.h.agent, self.st.head.position);
        Some(Add {
            id: format!("model/{agent}/{position}/{}", self.notes),
            data: Data::Notice(chatlog::Notice {
                event: NoticeEvent::MODEL,
                text,
                model: Some(model),
                at,
                ..chatlog::Notice::default()
            }),
        })
    }

    async fn take(&mut self, got: Received) -> Result<(), Error> {
        self.last_end = got.end;
        self.last_at = got.at;
        if let Some(exit) = got.exited().cloned() {
            self.exit(&got, exit).await;
            return Ok(());
        }
        let Got::Line { text, .. } = &got.what else {
            return Ok(());
        };
        let Ok(message) = Message::parse(text) else {
            return Ok(());
        };
        let response = message.is_response().then_some(&message);
        let number = response.and_then(|response| response.id.as_ref()?.as_number());
        if let Some(wait) = number.and_then(|number| self.waits.remove(&number)) {
            self.st.answered(wait.rpc);
            return self.answered(&got, &message, wait).await;
        }
        if message.is_request() {
            return self.request(&message, got.at).await;
        }
        if message.method == METHOD_QUOTA_STATUS_UPDATE {
            if let Ok(status) = message.decode_params() {
                self.heard_quota(&status, got.at).await;
            }
            return Ok(());
        }
        let is_replay = self.waiting(&[METHOD_SESSION_LOAD]).is_some();
        if message.method == METHOD_SESSION_UPDATE && !is_replay {
            return self.update(&got, &message).await;
        }
        Ok(())
    }

    async fn exit(&mut self, got: &Received, exit: Exit) {
        self.exited = true;
        let is_prompted = self.waiting(&[METHOD_SESSION_PROMPT]).is_some();
        if self.h.turn.open && (self.h.turn.own || is_prompted) {
            let end = self.exit_end(&exit);
            self.end_run(got, end);
        } else {
            self.close_compaction();
            let started =
                self.st.head.applied.agent == self.h.agent && !self.h.caps.awaiting_start_mode;
            let leaves = self.st.ending() || self.st.switching();
            if !leaves && !started && !self.stored.is_empty() {
                let name = &self.h.chat.harness().def().harness.display_name;
                let why = exit_start_error(name, &exit);
                self.fail_start(got, Failure::new(FailureKind::NotStarted, why));
            }
        }
        let agent = &self.h.agent;
        if !exit.stderr.is_empty() {
            let (code, stderr) = (exit.code, &exit.stderr);
            let line = format!("agent {agent} exited {code}: {stderr}");
            self.h.chat.logf(&line);
        } else if exit.host_gone {
            let line = format!("agent {agent} exited: harness host gone");
            self.h.chat.logf(&line);
        }
    }

    async fn answered(
        &mut self,
        got: &Received,
        message: &Message,
        wait: Wait,
    ) -> Result<(), Error> {
        match &wait.method[..] {
            METHOD_INITIALIZE => {
                let said: InitializeResult = match message.decode_result() {
                    Ok(said) => said,
                    Err(err) => {
                        self.setup_failed(got, err).await;
                        return Ok(());
                    }
                };
                let can = said.agent_capabilities;
                self.h.caps = AgentState {
                    load_session: can.load_session,
                    prompt_capabilities: can.prompt_capabilities,
                    mcp_capabilities: can.mcp_capabilities,
                    session_capabilities: can.session_capabilities,
                    steering: said.meta.steering.supported,
                    awaiting_start_mode: false,
                    launched: self.h.caps.launched.take(),
                };
                self.h.caps_journal.clone_from(&self.st.head.journal.host);
                if let Ok(state) = golang::json(&self.h.caps) {
                    self.st.set_state(state.into_bytes());
                }
                if can.quota.is_some() {
                    self.ask_quota()?;
                }
                self.open_session().await
            }
            METHOD_QUOTA_STATUS => {
                if let Ok(status) = message.decode_result() {
                    self.heard_quota(&status, got.at).await;
                }
                Ok(())
            }
            METHOD_SESSION_NEW => {
                let session: NewSessionResult = match message.decode_result() {
                    Ok(session) => session,
                    Err(err) => {
                        self.setup_failed(got, err).await;
                        return Ok(());
                    }
                };
                self.session.clone_from(&session.session_id);
                self.st.set_agent_session(&session.session_id);
                let startup_meta = &self.h.chat.harness().def().startup_meta;
                self.h.startup = meta_text(message.result.text(), startup_meta);
                if self.h.instructs_by_reopening() {
                    self.h.created = session.session_id;
                    return self.open_session().await;
                }
                self.started(session.config_options, &wait.input, true)
                    .await
            }
            METHOD_SESSION_RESUME | METHOD_SESSION_LOAD => self.reopened(got, message, wait).await,
            METHOD_SET_CONFIG_OPTION => {
                self.config_set(got, message, &wait);
                Ok(())
            }
            METHOD_SESSION_PROMPT => {
                if self.h.turn.open && self.waiting(&[METHOD_SESSION_PROMPT]).is_none() {
                    let end = self.prompt_end(message);
                    self.end_run(got, end);
                }
                Ok(())
            }
            PROMPT_BESIDE => {
                self.answered_beside(message, &wait.input);
                Ok(())
            }
            METHOD_SESSION_STEERING => {
                self.steered(got, message, &wait.input).await;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    async fn reopened(
        &mut self,
        got: &Received,
        message: &Message,
        wait: Wait,
    ) -> Result<(), Error> {
        if let Some(from) = self.opens_from() {
            self.session = from;
        }
        let Some(refused) = &message.error else {
            return match message.decode_result::<LoadSessionResult>() {
                Ok(loaded) => {
                    if self.st.head.agent_session.is_empty() {
                        self.st.set_agent_session(&self.session);
                    }
                    self.started(loaded.config_options, &wait.input, false)
                        .await
                }
                Err(_) => Ok(()),
            };
        };
        self.h
            .chat
            .logf(&format!("{} refused: {refused}", wait.method));
        if wait.method == METHOD_SESSION_RESUME && self.h.caps.load_session {
            return self.load_session(METHOD_SESSION_LOAD).await;
        }
        if self.session == self.h.created {
            let refused = NoResult::Refused(refused.clone());
            self.setup_failed(got, refused).await;
            return Ok(());
        }
        self.start_over(got.at).await
    }

    fn set_awaiting_start_mode(&mut self, awaiting: bool) {
        if self.h.caps.awaiting_start_mode == awaiting {
            return;
        }
        self.h.caps.awaiting_start_mode = awaiting;
        if let Ok(state) = golang::json(&self.h.caps) {
            self.st.set_state(state.into_bytes());
        }
    }

    fn mode_after_refusal(&self) -> &'static str {
        let def = self.h.chat.harness().def();
        if self.st.head.mode_pick.open && !self.st.head.mode_pick.before.is_empty() {
            def.permission_mode(self.st.head.mode_pick.before.as_str())
        } else {
            self.st.permission_mode()
        }
    }

    fn wider_at_start(&self, agent_mode: &str) -> Option<&'static str> {
        let def = self.h.chat.harness().def();
        def.wider_permission_mode(agent_mode, self.st.permission_mode())
            .or_else(|| def.wider_permission_mode(agent_mode, self.mode_after_refusal()))
    }

    fn fail_mode_start(&mut self, got: Option<&Received>, reason: &str, pick_gen: i64) {
        let got = match got {
            Some(got) => got.clone(),
            None => Received {
                end: self.last_end,
                at: self.last_at,
                what: Got::Line {
                    text: Vec::new(),
                    unterminated: false,
                },
            },
        };
        let text = self.st.permission_mode_refusal_text(reason);
        self.st.close_mode_pick(pick_gen);
        self.set_awaiting_start_mode(false);
        self.leave_unasked(text.clone());
        self.fail_start(&got, Failure::new(FailureKind::NotStarted, text.clone()));
        self.h
            .chat
            .logf(&format!("the agent did not switch mode at start: {text}"));
        self.st.stop();
    }

    fn config_set(&mut self, got: &Received, message: &Message, wait: &Wait) {
        match message.decode_result::<SetConfigOptionResult>() {
            Ok(set) => {
                self.set_config(set.config_options);
                self.apply_config_model();
                if let Some((pick_gen, chat_mode, target)) = parse_acp_mode_input(&wait.input) {
                    let confirmed = self.config.current(CATEGORY_MODE);
                    if self.h.caps.awaiting_start_mode
                        && pick_gen == self.st.head.mode_pick.generation
                        && confirmed != target
                        && self.wider_at_start(&confirmed).is_some()
                    {
                        self.fail_mode_start(Some(got), "it stayed in its current mode", pick_gen);
                        return;
                    }
                    let final_step = pick_gen == self.st.head.mode_pick.generation
                        && target == self.st.desired_agent_mode();
                    let confirmed_chat = match confirmed == target {
                        true => chat_mode,
                        false => "",
                    };
                    self.st.confirm_permission_mode(
                        &confirmed,
                        pick_gen,
                        confirmed_chat,
                        final_step,
                    );
                    if self.h.caps.awaiting_start_mode
                        && pick_gen == self.st.head.mode_pick.generation
                        && self.wider_at_start(&confirmed).is_none()
                    {
                        self.set_awaiting_start_mode(false);
                    }
                }
            }
            Err(err) if let Some((pick_gen, _, target)) = parse_acp_mode_input(&wait.input) => {
                if self.h.caps.awaiting_start_mode {
                    if self.st.head.mode_pick.generation != pick_gen {
                        return;
                    }
                    if self.wider_at_start(&self.st.applied.agent_mode).is_some() {
                        self.fail_mode_start(Some(got), &err.to_string(), pick_gen);
                        return;
                    }
                    self.set_awaiting_start_mode(false);
                }
                let id = format!("{}/{}", self.h.agent, wait.rpc);
                self.st
                    .permission_mode_refused(&id, got.at, &err.to_string(), pick_gen, target);
            }
            Err(err) => {
                let Some(pick_gen) = wait
                    .input
                    .rsplit_once('/')
                    .and_then(|(_, g)| g.parse::<i64>().ok())
                else {
                    return;
                };
                let now = self.model();
                let text = format!("could not switch the model: {err}");
                let notice = self.model_notice(got.at, now.clone(), text);
                self.settle_model(
                    &now.id,
                    &now.effort,
                    notice,
                    Some((pick_gen, err.to_string())),
                );
            }
        }
    }

    async fn steered(&mut self, got: &Received, message: &Message, input: &str) {
        let answer = message.decode_result::<SteeringResult>();
        let result = answer.as_ref().cloned().unwrap_or_default();
        if result.outcome != STEERING_INJECTED {
            let (outcome, reason) = (quote(&result.outcome), quote(&result.reason));
            let err = answer
                .err()
                .map_or_else(|| "none".into(), |err| err.to_string());
            let line = format!(
                "a steer waits for the turn's end: outcome {outcome}, reason {reason}, error {err}"
            );
            self.h.chat.logf(&line);
            self.h.steer_refused = self.h.turn.open;
            return;
        }
        let carried = self.stored.iter().find(|stored| stored.id == input);
        let Some(carried) = carried.cloned() else {
            return;
        };
        let ended = !self.h.turn.open;
        let mut stored = std::mem::take(&mut self.stored);
        self.take_steer(&mut stored, &carried, got.at).await;
        self.stored = stored;
        if ended {
            let end = self.usage_end(End {
                outcome: Outcome::ANSWERED,
                ..End::default()
            });
            self.end_run(got, end);
        }
    }

    async fn take_steer(&mut self, stored: &mut Vec<Input>, input: &Input, at: i64) {
        let (turn, st) = (&mut self.h.turn, &mut *self.st);
        let told = BotTold::default();
        let added = turn.take(st, stored, input, &input.id, told, at).await;
        if let Some(added) = added {
            self.h.tail.set_newest(added);
        }
    }

    /// The session that the chat goes on in, while the agent has not opened it yet.
    fn opens_from(&self) -> Option<String> {
        let from = self.st.head.open_from.as_ref();
        from.filter(|_| self.session.is_empty())
            .map(|from| from.session.clone())
    }

    async fn open_session(&mut self) -> Result<(), Error> {
        if let Some(from) = self.opens_from() {
            self.session = from;
            if self.h.caps.load_session {
                return self.load_session(METHOD_SESSION_LOAD).await;
            }
        }
        if self.session.is_empty() {
            return self.new_session().await;
        }
        if self.h.caps.session_capabilities.resume.is_some() {
            return self.load_session(METHOD_SESSION_RESUME).await;
        }
        if self.h.caps.load_session {
            return self.load_session(METHOD_SESSION_LOAD).await;
        }
        self.start_over(self.h.chat.now()).await
    }

    async fn new_session(&mut self) -> Result<(), Error> {
        let cwd = self.h.cwd().await;
        if self.h.instructs_by_reopening() {
            let params = NewSessionParams {
                cwd,
                ..NewSessionParams::default()
            };
            return self.call(METHOD_SESSION_NEW, &params, "");
        }
        let started = self.started_with();
        let tools = self.h.chat.tools().await;
        let (system_prompt, meta, with) = self.instructions(&tools, started).await;
        let params = NewSessionParams {
            cwd,
            mcp_servers: self.h.servers(tools),
            system_prompt,
            meta,
        };
        self.call(METHOD_SESSION_NEW, &params, &golang::json(&with)?)
    }

    async fn load_session(&mut self, method: &str) -> Result<(), Error> {
        let started = self.started_with();
        let tools = self.h.chat.tools().await;
        let (system_prompt, meta, with) = self.instructions(&tools, started).await;
        let params = LoadSessionParams {
            session_id: self.session.clone(),
            cwd: self.h.cwd().await,
            mcp_servers: self.h.servers(tools),
            system_prompt,
            meta,
        };
        self.call(method, &params, &golang::json(&with)?)
    }

    fn started_with(&self) -> Launched {
        let desired = &self.st.desired;
        let now = || Launched {
            instructions_version: None,
            tools_hash: desired.tools_hash.clone(),
        };
        self.h.caps.launched.clone().unwrap_or_else(now)
    }

    /// The instructions for a session, in the way that the agent takes them.
    async fn instructions(
        &self,
        tools: &Tools,
        started: Launched,
    ) -> (Option<SystemPrompt>, BTreeMap<String, Value>, OpenedWith) {
        let mut with = OpenedWith {
            instructions_in_session: self.h.takes_instructions_in_session(),
            tools_hash: started.tools_hash,
            ..OpenedWith::default()
        };
        if let Some(version) = started.instructions_version {
            (with.instructed, with.instructions_in_session) = (true, true);
            with.instructions_version = version;
            return (None, BTreeMap::new(), with);
        }
        if !with.instructions_in_session {
            return (None, BTreeMap::new(), with);
        }
        let (text, version) = self.h.instructions(tools).await;
        (with.instructed, with.instructions_version) = (true, version);
        if text.is_empty() {
            return (None, BTreeMap::new(), with);
        }
        if self.h.caps.session_capabilities.system_prompt.is_some() {
            let prompt = SystemPrompt {
                mode: SYSTEM_PROMPT_APPEND.into(),
                content: vec![ContentBlock::text(&text)],
            };
            return (Some(prompt), BTreeMap::new(), with);
        }
        let path = &self.h.chat.harness().def().instructions_meta;
        let mut meta = BTreeMap::new();
        if let Some((outermost, inner)) = path.split_first() {
            let within = |value, key: &&str| json!({*key: value});
            let value = inner.iter().rev().fold(Value::String(text), within);
            meta.insert(outermost.to_string(), value);
        }
        (None, meta, with)
    }

    async fn start_over(&mut self, at: i64) -> Result<(), Error> {
        self.st.change(Change::Add(Add {
            id: format!("reset/{}", self.h.agent),
            data: Data::Notice(chatlog::Notice {
                event: NoticeEvent::RESET,
                text: "the agent could not resume its session, so it starts over without what came before".into(),
                at,
                ..chatlog::Notice::default()
            }),
        }));
        self.st.forget_agent_session();
        let name = &self.h.chat.harness().def().harness.display_name;
        self.leave_unasked(format!("{name} no longer has the turns to write about"));
        self.new_session().await
    }

    async fn setup_failed(&mut self, got: &Received, err: NoResult) {
        let line = format!("the agent refused its session: {err}");
        let name = &self.h.chat.harness().def().harness.display_name;
        self.leave_unasked(wrote_none(name, &err));
        self.fail_start(got, refusal(&err, FailureKind::NotStarted));
        self.h.chat.logf(&line);
        self.st.stop();
    }

    /// Ends the runs that the stored inputs would have started, as no agent reads them.
    fn fail_start(&mut self, got: &Received, failure: Failure) {
        let mut stored = std::mem::take(&mut self.stored).into_iter();
        let Some(first) = stored.next() else {
            return;
        };
        let mut got = got.clone();
        if got.at == 0 {
            got.at = self.h.chat.now();
        }
        self.st.input(InputChange::Move(Move {
            id: first.id.clone(),
            to: InputState::UNSENT,
            ..Move::default()
        }));
        self.open_run(&first, got.at);
        let end = not_started(self.h.chat.harness().id(), &self.st.head, failure);
        let others: Vec<Input> = stored.collect();
        let (inputs, entries) = given_back(&others, &end.why(), got.at);
        inputs.into_iter().for_each(|input| self.st.input(input));
        entries.into_iter().for_each(|entry| self.st.change(entry));
        self.end_run(&got, end.clone());
        for other in others.iter().filter(|other| !other.compact.is_empty()) {
            self.st.compacted(&other.id, &end.why());
        }
        self.st.refuse_start(end.why());
    }

    fn exit_end(&mut self, exit: &Exit) -> End {
        let prompt = self.waiting(&[METHOD_SESSION_PROMPT]);
        let unread = prompt.filter(|prompt| prompt.rpc > exit.read);
        let Some(input) = unread.map(|prompt| prompt.input.clone()) else {
            return End::cut_short("", self.h.tail.unreturned(&self.h.agent));
        };
        if !input.is_empty() {
            self.st.input(InputChange::MarkUnsent(input));
        }
        End {
            stop_reason: STOP_UNSENT.into(),
            ..End::failed(Failure::new(
                FailureKind::AgentExited,
                "the agent ended before it read these words",
            ))
        }
    }

    fn prompt_end(&self, message: &Message) -> End {
        let result = match message.decode_result::<PromptResult>() {
            Ok(result) => result,
            Err(err) => {
                let end = End::failed(refusal(&err, FailureKind::Unknown));
                return self.usage_end(end);
            }
        };
        let turn = &self.h.turn;
        let mut end = match &result.stop_reason[..] {
            STOP_END_TURN => End {
                outcome: Outcome::ANSWERED,
                ..End::default()
            },
            STOP_CANCELLED if turn.stopped => End {
                outcome: Outcome::INTERRUPTED,
                ..End::default()
            },
            STOP_CANCELLED if turn.refused => End {
                outcome: Outcome::ANSWERED,
                ..End::default()
            },
            reason => End::failed(Failure::new(
                FailureKind::Unknown,
                format!("the agent stopped its run: {reason}"),
            )),
        };
        end.usage = result.usage.as_ref().map(used);
        end.stop_reason = result.stop_reason;
        self.usage_end(end)
    }

    /// The model that the agent last said it used, or the one that it is set to.
    pub(super) fn paid_model(&self) -> String {
        let told = self.h.usage.as_ref().map(UsageUpdate::model);
        told.filter(|model| !model.is_empty())
            .unwrap_or_else(|| self.config.current(CATEGORY_MODEL))
    }

    fn usage_end(&self, mut end: End) -> End {
        end.model = self.paid_model();
        let Some(usage) = &self.h.usage else {
            return end;
        };
        end.context = Some(chatlog::Context {
            used: usage.used,
            size: usage.size,
        });
        if let Some(cost) = &usage.cost {
            end.cost = Some(chatlog::Cost {
                amount: cost.amount,
                currency: cost.currency.clone(),
            });
        }
        end
    }

    async fn request(&mut self, message: &Message, at: i64) -> Result<(), Error> {
        let Some(id) = &message.id else {
            return Ok(());
        };
        if message.method != METHOD_REQUEST_PERMISSION {
            let refusal = format!("attn offers no {}", message.method);
            return self.reply_error(id, METHOD_NOT_FOUND, &refusal);
        }
        match message.decode_params::<RequestPermissionParams>() {
            Ok(asked) => self.permission(id, asked, at).await,
            Err(err) => self.reply_error(id, INVALID_PARAMS, &err),
        }
    }

    async fn update(&mut self, got: &Received, message: &Message) -> Result<(), Error> {
        let Ok(told) = message.decode_params::<SessionNotification>() else {
            return Ok(());
        };
        let Ok(Some(update)) = told.update.decode() else {
            return Ok(());
        };
        match update {
            Decoded::Chunk(chunk) => {
                let kind = &told.update.kind;
                let is_notice = self.h.is_startup_notice(kind, &chunk);
                self.said_in(&told.session_id, &chunk);
                if !is_notice && self.answers_beside() {
                    self.said_beside(kind, &chunk);
                } else if !is_notice && self.h.turn.open && self.h.turn.compact.is_empty() {
                    self.chunk(kind, &chunk, got);
                }
            }
            Decoded::ToolCall(call) => {
                return self.tool_call(&told.update.kind, &call, got.at).await;
            }
            Decoded::ConfigOption(update) => {
                self.set_config(update.config_options);
                self.apply_config_model();
                let now = self.model();
                let head = &self.st.head;
                let was_open = head.applied.agent == self.h.agent;
                let converged = self.waiting(&[METHOD_SET_CONFIG_OPTION]).is_none()
                    && self.st.applied.desired_gen == head.desired_gen;
                if was_open && converged && !now.id.is_empty() {
                    let before = head.desired.model.clone();
                    let notice = match before.is_unknown() || before.id() == now.id {
                        true => None,
                        false => {
                            let text = self.h.chat.runs_instead(&now.id, before.id()).await;
                            self.model_notice(got.at, now.clone(), text)
                        }
                    };
                    self.settle_model(&now.id, &now.effort, notice, None);
                }
            }
            Decoded::Compaction(update) => self.compaction_update(&update, got),
            Decoded::AvailableCommands(update) => self.available_commands(&update, got.at),
            Decoded::Usage(usage) => self.used(got, usage),
            Decoded::Cursor(cursor) => return self.mark_cursor(cursor).await,
            _ => {}
        }
        Ok(())
    }

    fn used(&mut self, got: &Received, usage: UsageUpdate) {
        let turn = &self.h.turn;
        if turn.open && !turn.compact.is_empty() && !turn.reported_compaction {
            return;
        }
        let ends_run = turn.open && turn.own && usage.cost.is_some();
        let end = match turn.stopped {
            true => End {
                outcome: Outcome::INTERRUPTED,
                stop_reason: STOP_CANCELLED.into(),
                ..End::default()
            },
            false => End {
                outcome: Outcome::ANSWERED,
                ..End::default()
            },
        };
        self.compacted_to(usage.used);
        self.h.seen.last_used = usage.used;
        self.h.usage = Some(usage);
        if ends_run {
            let end = self.usage_end(end);
            self.end_run(got, end);
        }
    }

    fn chunk(&mut self, kind: &str, chunk: &ContentChunk, got: &Received) {
        let text = &chunk.content.text;
        if chunk.content.kind != "text" || text.is_empty() {
            return;
        }
        let words = match kind {
            UPDATE_AGENT_MESSAGE_CHUNK => Words::Assistant,
            UPDATE_AGENT_THOUGHT_CHUNK => Words::Reasoning,
            _ => return,
        };
        self.h.forget_early_refusal();
        let same_message = chunk.message_id.is_empty() || chunk.message_id == self.h.message;
        let newest = self.h.tail.newest();
        let goes_on = |newest: &&Entry| {
            let sent = matches!(&*newest.data, Data::Assistant(said) if said.sent);
            same_message && !sent && words.is_kind_of(&newest.data)
        };
        if let Some(newest) = newest.filter(goes_on) {
            return self.st.change(Change::Append {
                id: newest.id.clone(),
                text: text.clone(),
            });
        }
        let id = format!("m/{}/{}", self.h.agent, got.end);
        self.add_newest(id, words.entry(text, got.at));
        self.h.message.clone_from(&chunk.message_id);
    }

    /// Adds an entry that what comes next may go on with.
    pub(super) fn add_newest(&mut self, id: String, data: Data) {
        let add = Add { id, data };
        self.h.tail.set_newest(entry_of(&add));
        self.st.change(Change::Add(add));
    }

    async fn pump(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        let set_up = self.is_set_up();
        if set_up && !self.st.ending() && !self.st.switching() {
            self.sync_permission_mode()?;
        }
        let is_prompted = self.waiting(&[METHOD_SESSION_PROMPT]).is_some();
        let turn = &self.h.turn;
        let opts = PumpOptions {
            ready: self.is_set_up() && !self.answers_beside(),
            active_turn: is_prompted || (turn.open && turn.own),
            can_send_while_open: false,
            steers: self.h.takes_steers()
                && !self.h.steer_refused
                && turn.compact.is_empty()
                && is_prompted
                && (self.h.caps.steering || self.st.holds().is_empty()),
            unanswered: self.steering(),
            stop_on_switch: true,
        };
        let mut stored = std::mem::take(&mut self.stored);
        let pumped = pump(self, ctx, &mut stored, opts).await;
        self.stored = stored;
        pumped
    }

    fn sync_permission_mode(&mut self) -> Result<(), Error> {
        if self.waiting_mode() {
            return Ok(());
        }
        let Some(mode) = self.st.pending_permission_mode() else {
            self.set_awaiting_start_mode(false);
            return Ok(());
        };
        let pick_gen = self.st.head.mode_pick.generation;
        let chat_mode = self.st.permission_mode();
        let option = self.config.option(CATEGORY_MODE);
        let Some(option) = option.filter(|_| self.config.offers(CATEGORY_MODE, mode)) else {
            let reason = "it offers no such mode";
            if self.h.caps.awaiting_start_mode
                && self.wider_at_start(&self.st.applied.agent_mode).is_some()
            {
                self.fail_mode_start(None, reason, pick_gen);
                return Ok(());
            }
            self.set_awaiting_start_mode(false);
            let id = format!("{}/{}", self.h.agent, self.st.head.position);
            let now = self.h.chat.now();
            self.st
                .permission_mode_refused(&id, now, reason, pick_gen, mode);
            return Ok(());
        };
        let params = SetConfigOptionParams {
            session_id: self.session.clone(),
            config_id: option.id.clone(),
            value: mode.into(),
        };
        let input = format!("{CATEGORY_MODE}/{pick_gen}/{chat_mode}/{mode}");
        self.call(METHOD_SET_CONFIG_OPTION, &params, &input)
    }

    fn prepare_run(&mut self, input: &Input, at: i64) {
        self.h.seen.awaiting_size = false;
        if !input.compact.is_empty() {
            self.asked_compaction(input, at);
        }
    }

    fn open_run(&mut self, input: &Input, at: i64) {
        self.prepare_run(input, at);
        if let Some(added) = self.h.turn.begin(self.st, input, at) {
            self.h.tail.set_newest(added);
        }
    }

    fn end_run(&mut self, got: &Received, mut end: End) {
        if self.st.applied.instructions_sent {
            let mut applied = self.st.applied.clone();
            applied.instructions_sent = false;
            let was_read = self.h.run_spoke || end.outcome == Outcome::ANSWERED;
            applied.instructed = applied.instructed && was_read;
            self.st.set_applied(applied);
        }
        if self.h.turn.open && !self.h.turn.compact.is_empty() {
            end = self.finish_compact_run(end);
        } else {
            self.close_compaction();
        }
        let quiet = self.h.turn.compact == CompactTrigger::IDLE;
        let failed = end.failure.is_some();
        let id = end_id(&self.h.agent, got);
        let harness = self.h.chat.harness().id();
        let turn = &mut self.h.turn;
        self.ended.clone_from(&id);
        let ended = turn.finish(self.st, id, end, got.at, harness, quiet);
        self.h.tail.set_newest(ended);
        (self.h.steer_refused, self.h.run_spoke) = (false, false);
        self.h.tail.forget_returned();
        if failed && !self.steering().is_empty() && !self.st.ending() {
            self.st.stop();
        }
    }

    /// Notes what the agent runs, now that its session is open.
    async fn started(
        &mut self,
        options: Vec<ConfigOption>,
        opened_with: &str,
        is_new: bool,
    ) -> Result<(), Error> {
        self.set_config(options);
        let with: OpenedWith = gojson::read(opened_with.as_bytes()).unwrap_or_default();
        let now = self.model();
        let harness = self.h.chat.harness().id().clone();
        let before = self.st.applied.clone();
        let mut applied = Applied {
            agent: self.h.agent.clone(),
            harness: harness.clone(),
            model: now.id.clone(),
            effort: now.effort.clone(),
            tools_hash: with.tools_hash.clone(),
            desired_gen: before.desired_gen,
            instructions_in_session: with.instructions_in_session,
            agent_mode: self.config.current(CATEGORY_MODE),
            ..Applied::default()
        };
        if is_new {
            applied.instructed = with.instructed;
            if with.instructed {
                applied.instructions_version = with.instructions_version;
            }
        } else if with.instructions_in_session && !self.reads_earlier_instructions().await? {
            applied.instructed = with.instructed;
            applied.instructions_version = with.instructions_version;
        } else if with.instructions_in_session
            || (before.harness == harness && !before.instructions_in_session)
        {
            applied.instructed = before.instructed;
            applied.instructions_version = before.instructions_version;
        }
        if self.h.reloads_at_compaction() {
            applied.instructions_loaded = with.instructions_version;
        }
        self.st.set_applied(applied);
        let awaiting = self.st.desired_agent_mode() != self.st.applied.agent_mode
            && self.wider_at_start(&self.st.applied.agent_mode).is_some();
        self.set_awaiting_start_mode(awaiting);
        if self.st.desired.model.is_unknown() && !now.id.is_empty() {
            let effort = match self.supports_effort() {
                true => or(&self.st.desired.effort, &now.effort).to_string(),
                false => String::new(),
            };
            self.settle_model(&now.id, &effort, None, None);
        }
        Ok(())
    }

    /// Whether the agent keeps the instructions it had, as it reads others only once it compacts.
    async fn reads_earlier_instructions(&self) -> Result<bool, Error> {
        let harness = self.h.chat.harness().id();
        if !self.h.reloads_at_compaction() || self.st.applied.harness != *harness {
            return Ok(false);
        }
        let log = self.h.chat.log();
        for kind in [EntryKind::User, EntryKind::Attn] {
            if log.first(0, kind).await?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn apply_config_model(&mut self) {
        let now = self.model();
        let mut applied = self.st.applied.clone();
        if applied.model != now.id || applied.effort != now.effort {
            (applied.model, applied.effort) = (now.id, now.effort);
            self.st.set_applied(applied);
        }
    }

    fn available_commands(&mut self, update: &AvailableCommandsUpdate, at: i64) {
        let def = self.h.chat.harness().def();
        let commands = update.available_commands.iter().filter_map(|command| {
            let name = command.name.trim();
            let name = name.strip_prefix('/').unwrap_or(name);
            let hint = command.input.as_ref().map_or("", |input| input.hint.trim());
            (!name.is_empty()).then(|| SlashCommand {
                name: name.into(),
                kind: attn_protocol::ChatSlashCommandKind::from_wire(def.command_kind(name)),
                description: command.description.trim().into(),
                hint: hint.into(),
            })
        });
        let commands = commands.collect();
        let (agent, position) = (&self.h.agent, self.st.head.position);
        let id = format!("cmds/{agent}/{position}/{}", self.notes + 1);
        let harness = self.h.chat.harness().id();
        let tail = &mut self.h.tail;
        if tail.set_commands(self.st, id, harness, commands, at) {
            self.notes += 1;
        }
    }

    fn set_option(&mut self, category: &str, value: String) -> Result<ReconcilePlan, Error> {
        let option = self.config.option(category);
        let params = SetConfigOptionParams {
            session_id: self.session.clone(),
            config_id: option.map(|option| option.id.clone()).unwrap_or_default(),
            value,
        };
        let input = format!("{category}/{}", self.st.head.model_pick.generation);
        self.call(METHOD_SET_CONFIG_OPTION, &params, &input)?;
        Ok(Convergence::Converging.into())
    }

    /// Asks the agent for the chosen model and effort, or gives up on what it does not offer.
    fn reconcile_model(&mut self, drift: Drift) -> Result<Option<ReconcilePlan>, Error> {
        let (now, desired) = (self.model(), self.st.desired.clone());
        let name = self.h.chat.harness().def().harness.display_name.clone();
        let at = self.h.chat.now();
        let pick_gen = self.st.head.model_pick.generation;
        if drift.model {
            if self.config.offers(CATEGORY_MODEL, desired.model.id()) {
                let set = self.set_option(CATEGORY_MODEL, desired.model.into());
                return set.map(Some);
            }
            let text = format!("{name} offers no model {}", desired.model.id());
            let notice = self.model_notice(at, now.clone(), text.clone());
            self.settle_model(&now.id, &now.effort, notice, Some((pick_gen, text)));
        } else if drift.effort {
            if self.supports_effort() && self.config.offers(CATEGORY_THOUGHT_LEVEL, &desired.effort)
            {
                let set = self.set_option(CATEGORY_THOUGHT_LEVEL, desired.effort);
                return set.map(Some);
            }
            let (notice, failed) = match self.supports_effort() {
                true => {
                    let text = format!("{name} offers no effort {} on {}", desired.effort, now.id);
                    let notice = self.model_notice(at, now.clone(), text.clone());
                    (notice, Some((pick_gen, text)))
                }
                false => (None, None),
            };
            self.settle_model(&now.id, &now.effort, notice, failed);
        } else if (desired.model.is_unknown() && !now.id.is_empty())
            || (desired.effort.is_empty() && !now.effort.is_empty())
        {
            let model = or(desired.model.id(), &now.id);
            let effort = or(&desired.effort, &now.effort);
            self.settle_model(model, effort, None, None);
        }
        Ok(None)
    }
}

fn instructed(applied: &Applied, version: i64) -> Applied {
    Applied {
        instructed: true,
        instructions_version: version,
        instructions_in_session: false,
        ..applied.clone()
    }
}

/// The failure of a request that the agent refused, of that kind when the refusal names none.
fn refusal(err: &NoResult, kind: FailureKind) -> Failure {
    let kind = match err {
        NoResult::Refused(refused) if refused.code == CODE_AUTH_REQUIRED => FailureKind::SignedOut,
        _ => kind,
    };
    Failure::new(kind, err.to_string())
}

fn exit_start_error(name: &str, exit: &Exit) -> String {
    if exit.host_gone {
        return "harness host gone".into();
    }
    match exit.stderr.trim() {
        "" => format!("{name} exited with code {}", exit.code),
        said => format!("{name} exited with code {}: {said}", exit.code),
    }
}

/// The text at the path in the _meta of a result.
fn meta_text(result: &str, path: &[&str]) -> String {
    if path.is_empty() {
        return String::new();
    }
    let text = gojson::with_value(result, |result| {
        let mut at = result.get("_meta")?;
        for key in path {
            at = at.get(key)?;
        }
        at.as_str().map(String::from)
    });
    text.flatten().unwrap_or_default()
}

impl Pumping for Fx<'_> {
    fn turn(&mut self) -> (&mut Turn, &mut Step) {
        (&mut self.h.turn, self.st)
    }

    async fn cancel_holds(&mut self) {
        approval::cancel(self).await;
    }

    async fn send_cancel(&mut self) -> Result<bool, Error> {
        self.failed()?;
        let params = CancelParams {
            session_id: self.session.clone(),
        };
        self.st
            .send(acp::notification(METHOD_SESSION_CANCEL, &params)?);
        Ok(true)
    }

    async fn steer(
        &mut self,
        stored: &mut Vec<Input>,
        input: Input,
        _: Vec<Input>,
    ) -> Result<(), Error> {
        let prompt = self.h.written(&input.text, &input.pictures).await?;
        let session_id = self.session.clone();
        if self.h.caps.steering {
            let params = SteeringParams {
                session_id,
                prompt,
                meta: SteeringMeta {
                    steering: SteeringIdle {
                        idle_behavior: STEERING_PROMPT_REQUIRED.into(),
                    },
                },
            };
            return self.call(METHOD_SESSION_STEERING, &params, &input.id);
        }
        let params = PromptParams { session_id, prompt };
        self.call(METHOD_SESSION_PROMPT, &params, &input.id)?;
        let now = self.st.now();
        self.take_steer(stored, &input, now).await;
        Ok(())
    }

    async fn reconcile(
        &mut self,
        drift: Drift,
        has_input: bool,
        is_command: bool,
    ) -> Result<ReconcilePlan, Error> {
        if self.waiting(&[METHOD_SET_CONFIG_OPTION]).is_some() {
            return Ok(Convergence::Converging.into());
        }
        let applied = &self.st.applied;
        let owes_instructions = match self.h.reloads_at_compaction() {
            true => self.st.desired.instructions_version != applied.instructions_loaded,
            false => {
                let in_session =
                    applied.instructions_in_session || self.h.takes_instructions_in_session();
                drift.instructions && in_session
            }
        };
        let can_restart = self.session.is_empty() || self.h.reopens();
        let owes_restart =
            applied.agent == self.h.agent && can_restart && (drift.tools || owes_instructions);
        if owes_restart && !self.h.tail.has_active_background(&self.h.agent) {
            return Ok(Convergence::RestartWhenIdle.into());
        }
        if self.config.option(CATEGORY_MODEL).is_some()
            && let Some(plan) = self.reconcile_model(drift)?
        {
            return Ok(plan);
        }
        if drift.instructions && !owes_restart && has_input && !is_command {
            let tools = self.h.chat.tools().await;
            let (text, version) = self.h.instructions(&tools).await;
            if !text.is_empty() {
                return Ok(ReconcilePlan {
                    action: Convergence::InjectPrompt,
                    instructions: text,
                    instructions_version: version,
                });
            }
            let applied = instructed(&self.st.applied, version);
            self.st.set_applied(applied);
        }
        Ok(Convergence::Converged.into())
    }

    async fn send(
        &mut self,
        input: &Input,
        plan: &ReconcilePlan,
        preface: &str,
    ) -> Result<(), Error> {
        let mut prompt = Vec::new();
        if !input.compact.is_empty() {
            prompt.push(ContentBlock::text(COMPACT_COMMAND));
        } else {
            if plan.action == Convergence::InjectPrompt {
                prompt.push(ContentBlock::text(&plan.instructions));
                let applied = instructed(&self.st.applied, plan.instructions_version);
                self.st.set_applied(Applied {
                    instructions_sent: true,
                    desired_gen: self.st.head.desired_gen,
                    ..applied
                });
            }
            if !preface.is_empty() {
                prompt.push(ContentBlock::text(preface));
            }
            for dropped in self.h.steers_the_stop_dropped().await? {
                let written = self.h.written(&dropped.text, &dropped.pictures);
                prompt.extend(written.await?);
            }
            let written = self.h.written(&input.text, &input.pictures);
            prompt.extend(written.await?);
        }
        let params = PromptParams {
            session_id: self.session.clone(),
            prompt,
        };
        self.call(METHOD_SESSION_PROMPT, &params, &input.id)?;
        pausepoint::at(points::ACP_PROMPT_OWED).await;
        Ok(())
    }

    fn before_begin(&mut self, input: &Input, at: i64) {
        self.prepare_run(input, at);
    }

    fn on_input_entry(&mut self, entry: Entry) {
        self.h.tail.set_newest(entry);
    }
}

pub(super) fn used(tokens: &acp::Usage) -> chatlog::Usage {
    chatlog::Usage {
        input: tokens.input_tokens,
        output: tokens.output_tokens,
        cached_read: tokens.cached_read_tokens,
        cached_write: tokens.cached_write_tokens,
    }
}

fn parse_acp_mode_input(input: &str) -> Option<(i64, &str, &str)> {
    let (g, rest) = input
        .strip_prefix(&format!("{CATEGORY_MODE}/"))?
        .split_once('/')?;
    let (chat_mode, mode) = rest.split_once('/')?;
    Some((g.parse().ok()?, chat_mode, mode))
}
