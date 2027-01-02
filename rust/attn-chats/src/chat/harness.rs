use std::collections::HashMap;
use std::sync::Arc;

use attn_adapters::chatdef::{self, Definition, EffortSource};
use attn_foundation::setting::{self, CHAT_AGENTS_ENABLED, YOUR_NAME};
use attn_harness::chat_commands::{ModelEfforts, builtin_chat_commands};
use attn_harness::chatlog::{
    self, AdmitRequest, Author, Batch, CannotGoBack, CannotGoOn, CompactTrigger, Failure,
    FailureKind, InputChange, RequestCommand, RequestOutcome, RequestStatus, StoredRequest,
};
use attn_harness::harness::{
    AdapterFacts, AgentTools, Approval, AssistantWindow, Availability, CHAT_LOG_GONE, Card,
    Conversation, ConversationRef, ConversationStore, Custody, Ending, FilesOf, GoOnFrom, Health,
    Host, ID, Input, Kind, LaunchConversation, LaunchRequest, Lifetime, NoChat, Outcome, Planned,
    RecoverPoint, Reporter, RowsQuery, SessionID, Turn, TurnEvent, TurnUse, Voice,
};
use attn_harness::timeline::{self, Harnesses, Query, Ran};
use attn_harness::{Error, RawJson, cause};
use attn_machine::courier;
use attn_protocol::{
    ChatFileDiff, ChatFrom, ChatPermission, ChatPointFiles, ChatStopTarget, ChatTree,
    ChatTreePlace, TranscriptActivityResult,
};
use attn_ptyhost::harnesshost::Hosts;
use attn_rt::CancelCtx;
use attn_rt::golang::{self, json};
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::BoxFuture;
use parking_lot::Mutex as ShortMutex;
use tokio::sync::{Mutex, Notify, oneshot, watch};

use super::beside::{Beside, GOT_MESSAGE};
use super::connections::Gate;
use super::plan_limits::PlanLimits;
use super::resume::last_end_before;
use super::transport::AgentTransport;
use super::{Chat, Connections, Mapper, Reported, attn_author, from_attn, millis_of, rests};

const STAYS_THERE: CannotGoBack = CannotGoBack(
    "The chat is at this message already. A summary and the files go only with a message that goes on from another one.",
);
/// The entry that shows that a chat's first agent did not start.
const FIRST_START: &str = "end/start";

/// Opens something once, for each that asks.
pub type Opening<T> = Arc<dyn Fn() -> attn_rt::BoxFuture<Result<Arc<T>, Error>> + Send + Sync>;

/// Makes the mapper of a chat's next agent, or of a question about the chat.
pub type Mappers = Arc<dyn Fn(&Arc<Chat>) -> Box<dyn Mapper> + Send + Sync>;

/// Reports live chat agent processes so the host can attribute them to their sessions.
pub trait ProcessTracker: Send + Sync {
    fn started(&self, journal: &str, session: &str, pid: i32, host_pid: i32);
    fn ended(&self, journal: &str);
}

#[derive(Clone)]
pub struct Deps {
    pub hosts: Opening<Hosts>,
    pub log: Opening<chatlog::Log>,
    pub(super) gate: Arc<ShortMutex<Gate>>,
    pub(super) transports: Arc<ShortMutex<HashMap<ID, Arc<dyn AgentTransport>>>>,
    mappers: Arc<ShortMutex<HashMap<ID, Mappers>>>,
    pub(super) tracker: Option<Arc<dyn ProcessTracker>>,
    pub(crate) plan_limits: Arc<PlanLimits>,
}

impl Deps {
    pub fn new(hosts: Opening<Hosts>, log: Opening<chatlog::Log>) -> Deps {
        Deps {
            hosts,
            log,
            gate: Arc::default(),
            transports: Arc::default(),
            mappers: Arc::default(),
            tracker: None,
            plan_limits: Arc::default(),
        }
    }

    pub fn with_tracker(mut self, tracker: Arc<dyn ProcessTracker>) -> Deps {
        self.tracker = Some(tracker);
        self
    }
}

/// The chats of one harness.
#[derive(Clone)]
pub struct Harness(Arc<Parts>);

struct Parts {
    def: Definition,
    host: Arc<dyn Host>,
    deps: Deps,
    mappers: Mappers,
    transport: Arc<dyn AgentTransport>,
    connections: Option<Connections>,
    /// Held while a chat's log is first read, so that a chat is loaded once.
    chats: Mutex<HashMap<SessionID, Arc<Chat>>>,
}

impl Harness {
    pub(crate) fn new(
        def: Definition,
        host: Arc<dyn Host>,
        deps: Deps,
        mappers: Mappers,
        transport: Arc<dyn AgentTransport>,
        connections: Option<Connections>,
    ) -> Harness {
        deps.transports
            .lock()
            .insert(def.id().clone(), transport.clone());
        deps.mappers
            .lock()
            .insert(def.id().clone(), mappers.clone());
        Harness(Arc::new(Parts {
            def,
            host,
            deps,
            mappers,
            transport,
            connections,
            chats: Mutex::default(),
        }))
    }

    pub(crate) fn connections(&self) -> Option<&Connections> {
        self.0.connections.as_ref()
    }

    pub fn def(&self) -> &Definition {
        &self.0.def
    }

    pub fn id(&self) -> &ID {
        self.0.def.id()
    }

    pub fn host(&self) -> &Arc<dyn Host> {
        &self.0.host
    }

    pub(super) fn deps(&self) -> &Deps {
        &self.0.deps
    }

    pub(crate) fn plan_limits(&self) -> &PlanLimits {
        &self.0.deps.plan_limits
    }

    pub(super) fn transport(&self) -> &Arc<dyn AgentTransport> {
        &self.0.transport
    }

    pub(super) fn transport_of(&self, harness: &str) -> Arc<dyn AgentTransport> {
        self.0
            .deps
            .transports
            .lock()
            .get(harness)
            .cloned()
            .unwrap_or_else(|| self.0.transport.clone())
    }

    pub(super) fn chats(&self) -> &Mutex<HashMap<SessionID, Arc<Chat>>> {
        &self.0.chats
    }

    pub(super) fn mapper_of(&self, chat: &Arc<Chat>) -> Box<dyn Mapper> {
        (self.0.mappers)(chat)
    }

    /// Where the agent of the harness that ran the chat said that it compacts itself.
    fn compacts_at(&self, chat: &Arc<Chat>, ran: Ran<'_>, agent_config: &str) -> Option<i64> {
        let mappers = self.0.deps.mappers.lock().get(ran.harness).cloned()?;
        mappers(chat).compacts_at(agent_config, ran.model)
    }

    /// Does a call to its end, as Go does, also when its caller stops waiting for the answer. A call that stops half way
    /// could leave an agent that nobody knows of.
    pub(crate) fn to_the_end<T, F>(&self, call: impl FnOnce(Harness) -> F) -> BoxFuture<'static, T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let life = self.host().life().clone();
        let work = call(self.clone());
        Box::pin(async move {
            let (tells, told) = oneshot::channel();
            let work = async move {
                let _ = tells.send(work.await);
            };
            if let Err(work) = life.go_or_hand_back("chatCall", work) {
                work.await;
            }
            told.await.expect("the call has ended")
        })
    }

    pub async fn enabled(&self) -> bool {
        self.off().await.is_ok()
    }

    /// Refuses while the harness's chats are off, and says what turns them on.
    pub async fn off(&self) -> Result<(), Error> {
        let host = self.host();
        if !setting::parse_bool(&host.setting(&CHAT_AGENTS_ENABLED).await) {
            let key = &CHAT_AGENTS_ENABLED.key;
            return Err(format!("chats are off: turn on {key}").into());
        }
        if let Some(feature) = self.def().feature
            && !setting::parse_bool(&host.setting(feature).await)
        {
            let name = &self.def().harness.display_name;
            return Err(format!("{name} is off in chats: turn on {}", feature.key).into());
        }
        Ok(())
    }

    pub async fn person(&self) -> Author {
        let trimmed = |text: String| Some(text.trim().to_string()).filter(|text| !text.is_empty());
        let login = std::env::var("USER").ok().and_then(trimmed);
        let login = login.unwrap_or_else(|| "you".into());
        let name = trimmed(self.host().setting(&YOUR_NAME).await);
        Author {
            name: name.unwrap_or_else(|| login.clone()),
            id: login,
        }
    }

    /// The environment that the harness's definition adds to an agent's.
    pub fn extra_env(&self, attn: Option<&AgentTools>) -> Vec<String> {
        self.def().extra_env(attn)
    }

    pub fn facts(&self) -> AdapterFacts {
        self.def().facts()
    }

    pub async fn health(&self) -> Health {
        let (offered, def) = (self.enabled().await, self.def());
        let host = self.host();
        host.executable_health(def.id(), Kind::Chat, &def.executable, offered)
            .await
    }

    pub fn plan(&self, req: &LaunchRequest) -> Planned {
        Planned {
            lifetime: Lifetime::InServer,
            conversation: LaunchConversation::is(req.session.as_str()),
        }
    }

    pub(super) async fn launch(&self, ctx: &CancelCtx, req: LaunchRequest) -> Result<(), Error> {
        let off = self.off().await;
        if off.is_err() && !req.keeps_failed_start {
            return off;
        }
        let chat = self.lookup_launch_chat(ctx, req.session.as_str()).await?;
        self.launch_chat_process(ctx, &chat, req, off).await
    }

    async fn lookup_launch_chat(&self, ctx: &CancelCtx, session: &str) -> Result<Arc<Chat>, Error> {
        let chat = self.asked(session).await?;
        if chat.has_gone(ctx).await? {
            return self.chat(session).await;
        }
        Ok(chat)
    }

    async fn launch_chat_process(
        &self,
        ctx: &CancelCtx,
        chat: &Arc<Chat>,
        req: LaunchRequest,
        off: Result<(), Error>,
    ) -> Result<(), Error> {
        let sessions = self.host().sessions();
        sessions
            .begin_launch(req.session.as_str(), "", chat.epoch(), "")
            .await;
        chat.init_desired(&req).await?;
        if off.is_ok() && self.connections().is_some() {
            let head = chat.log.head().await?;
            if let Err(why) = self
                .check_model(ctx, &head.desired, false, Voice::Attn)
                .await
            {
                if !req.initial_prompt.trim().is_empty() {
                    return Err(format!("Not started. {why}").into());
                }
                if !chat.has_agent().await {
                    let failure = Failure::from_error(&why, FailureKind::NotStarted);
                    chat.show_not_started(failure).await?;
                }
                return chat.report_started().await;
            }
        }
        let mut first = Batch::default();
        if !req.initial_prompt.trim().is_empty() {
            first
                .inputs
                .push(InputChange::Take(Box::new(chatlog::Input {
                    id: format!("{}:{}", req.session, req.lifecycle),
                    author: self.person().await,
                    text: req.initial_prompt.clone(),
                    turn: TurnUse::Queue,
                    ..chatlog::Input::default()
                })));
        }
        let started = match off {
            Ok(()) => chat.start_batch(ctx, Some(&req), first, None, false).await,
            off => off,
        };
        match started {
            Err(reason) if req.keeps_failed_start && ctx.err().is_none() => {
                chat.show_start_failed(ctx, FIRST_START, &reason, None)
                    .await
            }
            started => started,
        }
    }

    pub async fn chat(&self, session: &str) -> Result<Arc<Chat>, Error> {
        let mut chats = self.0.chats.lock().await;
        if let Some(chat) = chats.get(session) {
            return Ok(chat.clone());
        }
        let chat = self.open_chat_handle(session).await?;
        chats.insert(attn_protocol::SessionID::new(session), chat.clone());
        Ok(chat)
    }

    async fn open_chat_handle(&self, session: &str) -> Result<Arc<Chat>, Error> {
        let store = (self.0.deps.log)().await?;
        let log = store.chat(session);
        let rested = log.last_end().await?;
        let judged = match self.host().sessions().get(session).await {
            Some(shown) if !rests(&shown.state) => match last_called(&shown) {
                Some(at) => last_end_before(&log, at).await?,
                None => 0,
            },
            _ => rested,
        };
        Ok(Arc::new(Chat {
            h: self.clone(),
            id: attn_protocol::SessionID::new(session),
            log,
            store,
            state: Mutex::default(),
            syncing: Mutex::default(),
            reported: Mutex::new(Reported {
                rested,
                judged,
                ..Reported::default()
            }),
            draining: ShortMutex::default(),
            start_refused: ShortMutex::default(),
            beside: Beside::default(),
            asked: Notify::new(),
            conn: Mutex::default(),
            starting: ShortMutex::default(),
            started: ShortMutex::default(),
            first_step_over: ShortMutex::new(watch::Sender::new(true)),
            gone: watch::Sender::default(),
        }))
    }

    pub(super) async fn forget(&self, chat: &Arc<Chat>) {
        let mut chats = self.0.chats.lock().await;
        if chats
            .get(&chat.id)
            .is_some_and(|kept| Arc::ptr_eq(kept, chat))
        {
            chats.remove(&chat.id);
        }
    }

    pub async fn held_chat(&self, session: &str) -> Result<Arc<Chat>, Error> {
        if session.is_empty() {
            return Err(NoChat(attn_protocol::SessionID::new(session)).into());
        }
        self.off().await?;
        self.asked(session).await
    }

    /// The chat that something is asked of. When its storage failed, that is tried again.
    async fn asked(&self, session: &str) -> Result<Arc<Chat>, Error> {
        (self.0.deps.log)().await?.asked(session);
        self.chat(session).await
    }

    pub(super) fn conversation(&self, session: &str) -> Box<dyn Conversation> {
        Box::new(ChatConversation {
            h: self.clone(),
            session: attn_protocol::SessionID::new(session),
        })
    }

    pub async fn end(&self, ending: Ending) {
        let session = &ending.session;
        let chat = match self.asked(session.as_str()).await {
            Ok(chat) => chat,
            Err(err) => {
                let line = format!("{}: end chat {session}: {err}", self.id());
                return self.host().logf(&line);
            }
        };
        if let Err(err) = chat.take_up().await {
            chat.logf(&format!("find its agent to end it: {err}"));
        }
        chat.close(ending.keeps_log).await;
    }

    pub async fn recover(&self, ctx: &CancelCtx, point: RecoverPoint) {
        if point != RecoverPoint::Processes || !self.enabled().await {
            return;
        }
        let sessions = self.host().sessions();
        for session in sessions.list().await {
            if session.agent != *self.id()
                || session.kind != attn_protocol::SessionKind::Chat
                || sessions.remote(session.id.as_str()).await
            {
                continue;
            }
            if let Err(err) = self.recover_chat(ctx, session.id.as_str()).await {
                let line = format!("{}: recover chat {}: {err}", self.id(), session.id);
                self.host().logf(&line);
            }
        }
    }

    /// Reports a run as failed that the log cannot say so of.
    pub(super) async fn report_failed(&self, session: &str, turn: u64, why: &Error) {
        let event = TurnEvent {
            turn: Turn::Failed,
            epoch: session.into(),
            seq: turn,
            detail: why.to_string(),
            failure: Some(Failure::from_error(why, FailureKind::AttnFailed).kind),
            ..TurnEvent::default()
        };
        let host = self.host();
        let from = Reporter::Session(attn_protocol::SessionID::new(session));
        host.events().turn(&from, host.clock().wall(), event).await;
    }

    async fn recover_chat(&self, ctx: &CancelCtx, session: &str) -> Result<(), Error> {
        let sessions = self.host().sessions();
        let chat = match self.chat(session).await {
            Err(err) if chatlog::is_storage_failure(&err) => {
                let shown = sessions.get(session).await;
                if shown.is_some_and(|shown| !rests(&shown.state)) {
                    let last = sessions.last_turn(session, session).await;
                    self.report_failed(session, last + 1, &err).await;
                }
                return Err(err);
            }
            chat => chat?,
        };
        sessions.restore_run(session, chat.epoch()).await;
        chat.mark_bots_own().await?;
        if !chat.take_up().await? {
            chat.report_usage().await;
        }
        let turn = chat.turn_to_leave(ctx).await?;
        chat.claim(ctx, turn).await?;
        chat.start_after_last(ctx).await?;
        chat.report_rested().await?;
        chat.sync_compact_timer(ctx).await;
        chat.return_unread().await;
        Ok(())
    }

    pub async fn timeline(&self, session: &str) -> Result<courier::Source, Error> {
        let chat = self.held_chat(session).await?;
        let h = self.clone();
        let shown = chat.clone();
        let compact_threshold = move |ran: Ran<'_>, window: i64, agent_config: &str| match h
            .compacts_at(&shown, ran, agent_config)
        {
            Some(at) => window.min(at),
            None => chatdef::compact_threshold(ran.harness, ran.model, window),
        };
        let permission = |id: &str, picked: &str| {
            let def = chatdef::of(id)?;
            let modes = def.permission_modes().into_iter();
            Some(ChatPermission {
                mode: attn_protocol::ChatPermissionMode::from_wire(def.permission_mode(picked)),
                modes: modes
                    .map(attn_protocol::ChatPermissionMode::from_wire)
                    .collect(),
            })
        };
        let profile = self
            .host()
            .sessions()
            .get(session)
            .await
            .map(|session| session.profile_id)
            .unwrap_or_default();
        let host = self.host().clone();
        let h_cmds = self.clone();
        let builtin_commands = move |id: &str, model: &str| {
            let Some(def) = chatdef::of(id) else {
                return Vec::new();
            };
            let efforts = if def.efforts == EffortSource::None {
                ModelEfforts::Unavailable
            } else if id == h_cmds.id()
                && let Some(efforts) = h_cmds.connections().and_then(|c| c.model_efforts(model))
            {
                efforts
            } else {
                host.chat_model_efforts(profile.as_str(), id, model)
            };
            builtin_chat_commands(def.models, efforts.as_availability())
        };
        let harnesses = Harnesses {
            compact_threshold: Some(Arc::new(compact_threshold)),
            permission: Some(Arc::new(permission)),
            writes_notes: Some(Arc::new(|id| Some(chatdef::of(id)?.answers_beside))),
            builtin_commands: Some(Arc::new(builtin_commands)),
            plan_limits: Some(self.plan_limits().watch(self.host()).await),
            hides_branches: !chat.keeps_branches().await,
        };
        Ok(timeline::source(chat.log.clone(), session, harnesses))
    }

    pub async fn rows(&self, session: &str, query: RowsQuery) -> Result<RawJson, Error> {
        let chat = self.held_chat(session).await?;
        let log = match query.place {
            Some(place) => {
                let branch = chat.store.branch(session, place).await?;
                branch.ok_or_else(|| no_place(place))?
            }
            None => chat.log.clone(),
        };
        let query = Query {
            from: query.from.unwrap_or_default(),
            to: query.to.unwrap_or_default(),
            limit: query.limit.unwrap_or_default(),
            work: query.work.unwrap_or_default(),
            waiting: query.waiting,
        };
        let page = timeline::read_rows(&log, query).await?;
        Ok(RawJson::new(json(&page)?))
    }

    pub async fn interrupt(
        &self,
        ctx: &CancelCtx,
        session: &str,
        request: &str,
        target: Option<&ChatStopTarget>,
    ) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        chat.interrupt(ctx, request, target).await
    }

    pub async fn tree(&self, session: &str) -> Result<ChatTree, Error> {
        let chat = self.held_chat(session).await?;
        let places = chat.log.tree().await?.into_iter();
        let places = places.map(|place| ChatTreePlace {
            entry: place.entry,
            after: place.after,
            said: place.said,
            pictures: more_than_none(place.pictures),
            added: more_than_none(place.added),
            removed: more_than_none(place.removed),
            at: more_than_none(place.at),
            goes_on: place.why_not.is_none(),
            why_not: place.why_not.as_ref().map(why_not),
        });
        Ok(ChatTree {
            places: places.collect(),
        })
    }

    pub async fn point_files(
        &self,
        ctx: &CancelCtx,
        session: &str,
        of: FilesOf,
    ) -> Result<ChatPointFiles, Error> {
        let chat = self.held_chat(session).await?;
        chat.moves(ctx, of).await
    }

    pub async fn file_diff(
        &self,
        ctx: &CancelCtx,
        session: &str,
        of: FilesOf,
        path: &str,
    ) -> Result<ChatFileDiff, Error> {
        let chat = self.held_chat(session).await?;
        chat.file_diff(ctx, of, path).await
    }

    pub async fn approve(
        &self,
        ctx: &CancelCtx,
        session: &str,
        request: &str,
        call: &str,
        approval: Approval,
    ) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        chat.approve(ctx, request, call, approval).await
    }

    pub async fn hear(&self, ctx: &CancelCtx, session: &str) -> Result<(), Error> {
        self.asked(session).await?.hear(ctx).await
    }

    pub async fn send(&self, ctx: &CancelCtx, session: &str, text: String) -> Result<bool, Error> {
        self.asked(session).await?.send(ctx, text).await
    }

    pub async fn react(&self, ctx: &CancelCtx, session: &str, emoji: String) -> Result<(), Error> {
        self.asked(session).await?.react(ctx, emoji).await
    }

    pub async fn place(&self, ctx: &CancelCtx, session: &str, card: Card) -> Result<String, Error> {
        self.held_chat(session).await?.place(ctx, card).await
    }

    pub async fn user_acted(&self, session: &str) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        let batch = Batch {
            stopped_at: Some(0),
            ..Batch::default()
        };
        chat.log.commit(batch).await?;
        chat.clear_start_refusal();
        Ok(())
    }
}

/// When the session's turn last opened or was put away.
fn last_called(session: &attn_protocol::Session) -> Option<i64> {
    let stamps = [&session.turn_opened_at, &session.turn_settled_at];
    let times = stamps.into_iter().flatten();
    let newest = times.filter_map(|at| golang::parse_rfc3339(at)).max();
    newest.map(millis_of)
}

fn no_place(place: i64) -> String {
    format!("this chat has no place {place}")
}

fn more_than_none(count: i64) -> Option<i64> {
    (count != 0).then_some(count)
}

/// Why the chat can only show a place, for the person.
fn why_not(why: &CannotGoOn) -> String {
    let name = |id: &ID| match chatdef::of(id) {
        Some(def) => def.harness.display_name.clone(),
        None => id.clone(),
    };
    match why {
        CannotGoOn::Unmarked => {
            "No agent can go on from this message, so you can only read it.".into()
        }
        CannotGoOn::Ran(by) => {
            let by = name(by);
            format!("{by} ran this branch. Switch the chat to {by} to go on from here.")
        }
        CannotGoOn::Gone(by) => {
            let by = name(by);
            format!("{by} no longer holds this branch, so you can only read it.")
        }
    }
}

/// Says to the person what the log says to its callers.
pub(super) fn for_the_person(err: Error) -> Error {
    match cause::<CannotGoOn>(&*err) {
        Some(why) => why_not(why).into(),
        None => err,
    }
}

#[derive(Clone)]
struct ChatConversation {
    h: Harness,
    session: SessionID,
}

fn deferred(reason: impl ToString) -> Custody {
    Custody {
        outcome: Outcome::Deferred,
        reason: reason.to_string(),
        ..Custody::default()
    }
}

fn broke(why: Error) -> Custody {
    Custody {
        failure: Some(Failure::from_error(&why, FailureKind::AttnFailed)),
        ..deferred(why)
    }
}

fn came_from(input: &Input) -> Option<ChatFrom> {
    match input.voice {
        Voice::User => None,
        Voice::Attn => Some(input.from.clone().unwrap_or_else(from_attn)),
    }
}

impl ChatConversation {
    async fn refused(
        &self,
        ctx: &CancelCtx,
        chat: &Chat,
        input: &Input,
    ) -> Result<Option<Custody>, Error> {
        let head = chat.log.head().await?;
        let result = self
            .h
            .check_model(ctx, &head.desired, input.send_anyway, input.voice)
            .await;
        let the_persons = input.voice == Voice::User && input.ring.is_none();
        if result.is_ok()
            && let Some(at) = chat.holding(&head, the_persons)
        {
            return Ok(Some(stopped(at)));
        }
        Ok(result.err().map(|reason| Custody {
            outcome: Outcome::Rejected,
            reason: match input.voice {
                Voice::User => reason.to_string(),
                Voice::Attn => format!("Not started. {reason}"),
            },
            failure: Some(Failure::from_error(&reason, FailureKind::Unknown)),
            ..Custody::default()
        }))
    }

    fn taken(&self, took_as: TurnUse) -> Custody {
        Custody {
            outcome: Outcome::Taken,
            at: Some(self.h.host().clock().wall()),
            took_as,
            ..Custody::default()
        }
    }

    fn custody_of(&self, req: &StoredRequest, took_as: TurnUse) -> Custody {
        match req.status {
            RequestStatus::Done | RequestStatus::Pending => self.taken(took_as),
            RequestStatus::Refused | RequestStatus::Failed => {
                let failure = req
                    .failure
                    .clone()
                    .unwrap_or_else(|| Failure::new(FailureKind::Unknown, req.error().to_string()));
                Custody {
                    outcome: Outcome::Rejected,
                    reason: failure.to_string(),
                    failure: Some(failure),
                    ..Custody::default()
                }
            }
        }
    }

    async fn refuse_custody(
        &self,
        chat: &Chat,
        is_client: bool,
        request_id: &str,
        command: RequestCommand,
        refused: Custody,
    ) -> Result<Custody, Error> {
        if !is_client || refused.outcome != Outcome::Rejected {
            return Ok(refused);
        }
        let failure = refused
            .failure
            .clone()
            .unwrap_or_else(|| Failure::new(FailureKind::Unknown, refused.reason.clone()));
        let stored = chat
            .log
            .record_request(AdmitRequest::refused(request_id, command, failure))
            .await?;
        Ok(self.custody_of(&stored, TurnUse::Queue))
    }

    async fn try_deliver(&self, ctx: &CancelCtx, input: Input) -> Result<Custody, Error> {
        let chat = self.h.held_chat(self.session.as_str()).await?;
        let users = input.voice == Voice::User;
        let the_persons = users && input.ring.is_none();
        let is_client = the_persons && input.from.is_none() && !input.request_id.is_empty();
        if is_client && let Some(existing) = chat.log.request(&input.request_id).await? {
            return Ok(self.custody_of(&existing, TurnUse::Queue));
        }
        if let Some(refused) = self.refused(ctx, &chat, &input).await? {
            return self
                .refuse_custody(
                    &chat,
                    is_client,
                    &input.request_id,
                    RequestCommand::Send,
                    refused,
                )
                .await;
        }
        if let Some(from) = input.go_on_from.clone() {
            if from.place != chat.log.place().await? {
                return self.go_on(ctx, &chat, from, input, is_client).await;
            }
            if from.restore_files || !from.note.is_empty() {
                return self
                    .refuse_custody(
                        &chat,
                        is_client,
                        &input.request_id,
                        RequestCommand::Send,
                        rejected(&STAYS_THERE.into()),
                    )
                    .await;
            }
        }
        if input.comes_back {
            chat.return_words().await;
        }
        if the_persons {
            chat.clear_start_refusal();
        } else if let Some(refusal) = chat.start_refusal() {
            return Ok(deferred(refusal));
        }
        let mut turn = input.turn;
        if users && turn == TurnUse::Queue && !input.after_turn {
            turn = TurnUse::Steer;
        }
        if turn == TurnUse::Steer && chat.names_command(&input.text).await? {
            turn = TurnUse::Queue;
        }
        let took = chat.took_as(ctx, turn).await?;
        let request =
            is_client.then(|| AdmitRequest::done(&input.request_id, RequestCommand::Send));
        let mut batch = Batch {
            cancel_holds: took == TurnUse::Interrupt,
            stopped_at: the_persons.then_some(0),
            request,
            ..Batch::default()
        };
        let from = came_from(&input);
        let ring = input.ring.is_some();
        batch
            .inputs
            .push(InputChange::Take(Box::new(chatlog::Input {
                id: input.id,
                author: match users {
                    true => self.h.person().await,
                    false => attn_author(),
                },
                text: input.text,
                pictures: chat.log.keep_pictures(input.pictures).await?,
                turn: match turn {
                    TurnUse::Steer => TurnUse::Steer,
                    _ => took,
                },
                ring: input.ring,
                from,
                bot_instructions: input.bot_instructions,
                ask: input.ask,
                shown: input.shown,
                comes_back: input.comes_back,
                ..chatlog::Input::default()
            })));
        if ring {
            chat.beside.drop_question(GOT_MESSAGE);
            chat.start_batch(ctx, None, batch, None, false).await?;
            chat.disarm_compact_timer().await;
            Ok(self.taken(took))
        } else {
            let outcome = chat.keep_and_serve(ctx, batch, input.send_anyway).await?;
            Ok(self.custody_of(outcome.request(), took))
        }
    }

    /// Goes on from a place that the live branch does not end with.
    async fn go_on(
        &self,
        ctx: &CancelCtx,
        chat: &Arc<Chat>,
        from: GoOnFrom,
        input: Input,
        is_client: bool,
    ) -> Result<Custody, Error> {
        let request_id = input.request_id.clone();
        let refusal = if !chat.keeps_branches().await {
            Some(no_place(from.place).into())
        } else if let Err(err) = chat.log.require_way(from.place).await {
            Some(for_the_person(err))
        } else if from.restore_files {
            chat.preview_files(ctx, from.place).await.err()
        } else {
            None
        };
        if let Some(err) = refusal {
            return self
                .refuse_custody(
                    chat,
                    is_client,
                    &request_id,
                    RequestCommand::Send,
                    rejected(&err),
                )
                .await;
        }
        if input.comes_back {
            chat.return_words().await;
        }
        chat.clear_start_refusal();
        let asked = chatlog::GoBack {
            to: from.place,
            request_id: from.request_id,
            note: from.note,
            files: from.restore_files,
            ..chatlog::GoBack::default()
        };
        let send_anyway = input.send_anyway;
        let input = chatlog::Input {
            id: input.id,
            author: self.h.person().await,
            text: input.text,
            pictures: chat.log.keep_pictures(input.pictures).await?,
            turn: TurnUse::Queue,
            ask: input.ask,
            shown: input.shown,
            go_back: Some(asked),
            comes_back: input.comes_back,
            ..chatlog::Input::default()
        };
        let request = is_client.then(|| AdmitRequest::pending(&request_id, RequestCommand::Send));
        match chat
            .keep_go_back(ctx, input, request, send_anyway)
            .await
            .map_err(for_the_person)
        {
            Err(err) if cause::<CannotGoBack>(&*err).is_some() => Ok(rejected(&err)),
            Ok(outcome) => Ok(self.custody_of(outcome.request(), TurnUse::Queue)),
            Err(err) => Err(err),
        }
    }

    async fn try_compact(&self, ctx: &CancelCtx, input: Input) -> Result<Custody, Error> {
        let chat = self.h.held_chat(self.session.as_str()).await?;
        let the_persons = input.voice == Voice::User && input.ring.is_none();
        let is_client = the_persons && input.from.is_none() && !input.request_id.is_empty();
        if is_client && let Some(existing) = chat.log.request(&input.request_id).await? {
            return Ok(self.custody_of(&existing, TurnUse::Queue));
        }
        if let Some(refused) = self.refused(ctx, &chat, &input).await? {
            return self
                .refuse_custody(
                    &chat,
                    is_client,
                    &input.request_id,
                    RequestCommand::Compact,
                    refused,
                )
                .await;
        }
        if the_persons {
            chat.clear_start_refusal();
        }
        let request =
            is_client.then(|| AdmitRequest::done(&input.request_id, RequestCommand::Compact));
        let batch = Batch {
            inputs: vec![InputChange::TakeFirst(vec![chatlog::Input {
                id: input.id,
                author: attn_author(),
                turn: TurnUse::Queue,
                compact: CompactTrigger::REQUEST,
                ..chatlog::Input::default()
            }])],
            drop_idle_compact: true,
            stopped_at: the_persons.then_some(0),
            request,
            ..Batch::default()
        };
        let outcome = chat.keep_and_serve(ctx, batch, input.send_anyway).await?;
        Ok(self.custody_of(outcome.request(), TurnUse::Queue))
    }
}

impl Chat {
    /// Once the chat has the input, an agent that does not start shows in the chat and refuses nothing.
    async fn keep_and_serve(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        batch: Batch,
        send_anyway: bool,
    ) -> Result<RequestOutcome, Error> {
        self.beside.drop_question(GOT_MESSAGE);
        let _ = self.sync_desired().await;
        let allowed: Vec<_> = batch
            .inputs
            .iter()
            .filter(|_| send_anyway)
            .flat_map(|change| match change {
                InputChange::Take(input) => std::slice::from_ref(&**input),
                InputChange::TakeFirst(inputs) => inputs,
                _ => &[],
            })
            .map(|input| input.id.clone())
            .collect();
        self.allow(&allowed);
        let (_, outcome) = match self.commit_request(ctx, batch).await {
            Err(why) => {
                self.forget_allowed(&allowed);
                return Err(why);
            }
            Ok(committed) => committed,
        };
        if outcome.is_existing() {
            self.forget_allowed(&allowed);
            return Ok(outcome);
        }
        self.disarm_compact_timer().await;
        let _ = self.serve_stored(ctx).await;
        Ok(outcome)
    }

    /// Keeps an input that takes the chat back once what runs has stopped.
    async fn keep_go_back(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        input: chatlog::Input,
        request: Option<AdmitRequest>,
        send_anyway: bool,
    ) -> Result<RequestOutcome, Error> {
        let batch = Batch {
            inputs: vec![InputChange::Take(Box::new(input))],
            cancel_holds: true,
            stopped_at: Some(0),
            request,
            ..Batch::default()
        };
        self.keep_and_serve(ctx, batch, send_anyway).await
    }
}

fn rejected(why: &Error) -> Custody {
    Custody {
        outcome: Outcome::Rejected,
        reason: why.to_string(),
        failure: Some(Failure::from_error(why, FailureKind::Unknown)),
        ..Custody::default()
    }
}

fn stopped(at: std::time::SystemTime) -> Custody {
    Custody {
        outcome: Outcome::Stopped,
        at: Some(at),
        ..Custody::default()
    }
}

impl Conversation for ChatConversation {
    fn deliver<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        let (chat, ctx) = (self.clone(), ctx.clone());
        self.h.to_the_end(|_| async move {
            let took = chat.try_deliver(&ctx, input).await;
            took.unwrap_or_else(broke)
        })
    }

    fn compact<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        let (chat, ctx) = (self.clone(), ctx.clone());
        self.h.to_the_end(|_| async move {
            let took = chat.try_compact(&ctx, input).await;
            took.unwrap_or_else(broke)
        })
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            match self.session.is_empty() {
                true => Err(NoChat(self.session.clone()).into()),
                false => self.h.off().await,
            }
        })
    }
}

impl Harness {
    async fn has_log(&self, session: &str) -> Availability {
        let read = async {
            let log = (self.0.deps.log)().await?;
            log.asked(session);
            log.chat(session).head().await
        };
        match read.await {
            Ok(head) if head.position > 0 => Availability {
                resumable: true,
                ..Availability::default()
            },
            Ok(_) => Availability {
                reason: CHAT_LOG_GONE.into(),
                gone: true,
                ..Availability::default()
            },
            Err(err) => Availability {
                reason: format!("read the log of chat {session}: {err}"),
                check_failed: true,
                ..Availability::default()
            },
        }
    }
}

impl ConversationStore for Harness {
    fn check<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        refs: &'a [ConversationRef],
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        Box::pin(async move {
            let mut checked = HashMap::new();
            for asked in refs {
                checked.insert(asked.clone(), self.has_log(asked.session.as_str()).await);
            }
            checked
        })
    }

    fn prepare<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(std::future::ready(Ok(false)))
    }

    fn admit<'a>(&'a self, _conversation: &'a ConversationRef) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn page<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        Box::pin(self.read_page(conversation, options))
    }

    fn last_reply<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        max: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(self.read_last_reply(conversation, max))
    }

    fn window<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        Box::pin(async move {
            let window = self.read_assistant_window(conversation).await;
            let read = window.is_some();
            (window.unwrap_or_default(), read)
        })
    }

    fn activity<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        kind: &'a str,
        cursor: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        Box::pin(self.read_activity(conversation, kind, cursor))
    }

    fn version<'a>(&'a self, _conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(std::future::ready(String::new()))
    }

    fn locate<'a>(&'a self, _conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(std::future::ready(String::new()))
    }

    fn id_from_path(&self, _path: &str) -> String {
        String::new()
    }
}
