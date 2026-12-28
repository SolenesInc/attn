use std::collections::HashMap;
use std::sync::Arc;

use attn_adapters::chatdef::{self, Definition};
use attn_foundation::setting::{self, CHAT_AGENTS_ENABLED, CHAT_GO_BACK_ENABLED, YOUR_NAME};
use attn_harness::chatlog::{
    self, Author, Batch, CannotGoBack, CannotGoOn, CompactTrigger, Failure, FailureKind, Head,
    InputChange,
};
use attn_harness::harness::{
    AdapterFacts, AgentTools, Approval, AssistantWindow, Availability, BackTo, CHAT_LOG_GONE, Card,
    Conversation, ConversationRef, ConversationStore, Custody, Ending, FilesOf, Health, Host, ID,
    Input, Kind, LaunchConversation, LaunchRequest, Lifetime, NoChat, NoteOf, Outcome, Planned,
    RecoverPoint, Reporter, RowsQuery, SessionID, Turn, TurnEvent, TurnUse, Voice,
};
use attn_harness::timeline::{self, Harnesses, Query};
use attn_harness::{Error, RawJson, cause};
use attn_machine::courier;
use attn_protocol::{
    ChatFileDiff, ChatFrom, ChatPermission, ChatPointFiles, ChatStopTarget, ChatTree,
    ChatTreePlace, TranscriptActivityResult,
};
use attn_ptyhost::harnesshost::Hosts;
use attn_rt::CancelCtx;
use attn_rt::golang::json;
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::BoxFuture;
use parking_lot::Mutex as ShortMutex;
use tokio::sync::{Mutex, Notify, oneshot, watch};

use super::beside::{Beside, GOT_MESSAGE};
use super::connections::Gate;
use super::{Chat, Connections, Mapper, Reported, attn_author, from_attn, rests};

const NO_BRANCHES: CannotGoBack = CannotGoBack("this chat has no branches");
const STAYS_THERE: CannotGoBack = CannotGoBack(
    "The chat is at this message already. A summary and the files go only with a message that goes on from another one.",
);
const OLD_CLIENT: CannotGoBack = CannotGoBack(
    "This chat keeps every branch now. Update attn on this device to go back to an earlier message.",
);

/// The entry that shows that a chat's first agent did not start.
const FIRST_START: &str = "end/start";

/// Opens something once, for each that asks.
pub type Opening<T> = Arc<dyn Fn() -> attn_rt::BoxFuture<Result<Arc<T>, Error>> + Send + Sync>;

/// Makes the mapper of a chat's next agent, or of a question about the chat.
pub type Mappers = Arc<dyn Fn(&Arc<Chat>) -> Box<dyn Mapper> + Send + Sync>;

#[derive(Clone)]
pub struct Deps {
    pub hosts: Opening<Hosts>,
    pub log: Opening<chatlog::Log>,
    pub(super) gate: Arc<ShortMutex<Gate>>,
}

impl Deps {
    pub fn new(hosts: Opening<Hosts>, log: Opening<chatlog::Log>) -> Deps {
        Deps {
            hosts,
            log,
            gate: Arc::default(),
        }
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
    connections: Option<Connections>,
    /// Held while a chat's log is first read, so that a chat is loaded once.
    chats: Mutex<HashMap<SessionID, Arc<Chat>>>,
    /// Whether chats may go back, as a timeline reads it while it cannot wait.
    go_back_on: ShortMutex<bool>,
}

impl Harness {
    pub(crate) fn new(
        def: Definition,
        host: Arc<dyn Host>,
        deps: Deps,
        mappers: Mappers,
        connections: Option<Connections>,
    ) -> Harness {
        Harness(Arc::new(Parts {
            def,
            host,
            deps,
            mappers,
            connections,
            chats: Mutex::default(),
            go_back_on: ShortMutex::default(),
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

    pub(super) fn chats(&self) -> &Mutex<HashMap<SessionID, Arc<Chat>>> {
        &self.0.chats
    }

    pub(super) fn mapper_of(&self, chat: &Arc<Chat>) -> Box<dyn Mapper> {
        (self.0.mappers)(chat)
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

    async fn read_go_back(&self) {
        let on = setting::parse_bool(&self.host().setting(&CHAT_GO_BACK_ENABLED).await);
        *self.0.go_back_on.lock() = on;
    }

    pub(super) async fn going_back_is_on(&self) -> bool {
        self.read_go_back().await;
        self.goes_back(self.id()).is_some()
    }

    /// How a chat goes back while that harness runs it.
    fn goes_back(&self, id: &str) -> Option<timeline::GoesBack> {
        let def = chatdef::of(id)?;
        let how = def.way_back()?;
        self.0.go_back_on.lock().then(|| timeline::GoesBack {
            harness: id.into(),
            keeps_turns: how.keeps_turns(),
            to_first: def.goes_back.is_some(),
            writes_notes: def.answers_beside,
        })
    }

    pub(super) async fn read_timeline_setting(&self, changed: &str) {
        if changed == CHAT_GO_BACK_ENABLED.key {
            self.read_go_back().await;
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
            conversation: LaunchConversation::is(req.session.clone()),
        }
    }

    pub(super) async fn launch(&self, ctx: &CancelCtx, req: LaunchRequest) -> Result<(), Error> {
        let off = self.off().await;
        if off.is_err() && !req.keeps_failed_start {
            return off;
        }
        let mut chat = self.chat(&req.session).await?;
        if chat.has_gone(ctx).await? {
            chat = self.chat(&req.session).await?;
        }
        let sessions = self.host().sessions();
        sessions
            .begin_launch(&req.session, "", chat.epoch(), "")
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
                chat.report_started(&head).await;
                return Ok(());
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
            Ok(()) => chat.start_batch(ctx, Some(&req), first).await,
            off => off,
        };
        match started {
            Err(reason) if req.keeps_failed_start && ctx.err().is_none() => {
                chat.show_start_failed(ctx, FIRST_START, &reason).await
            }
            started => started,
        }
    }

    pub async fn chat(&self, session: &str) -> Result<Arc<Chat>, Error> {
        let mut chats = self.0.chats.lock().await;
        if let Some(chat) = chats.get(session) {
            return Ok(chat.clone());
        }
        let store = (self.0.deps.log)().await?;
        let log = store.chat(session);
        let rested = log.last_end().await?;
        let chat = Arc::new(Chat {
            h: self.clone(),
            id: session.into(),
            log,
            store,
            state: Mutex::default(),
            syncing: Mutex::default(),
            reported: Mutex::new(Reported {
                rested,
                ..Reported::default()
            }),
            draining: ShortMutex::default(),
            start_refused: ShortMutex::default(),
            beside: Beside::default(),
            asked: Notify::new(),
            gone: watch::Sender::default(),
        });
        chats.insert(session.into(), chat.clone());
        Ok(chat)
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
            return Err(NoChat(session.into()).into());
        }
        self.off().await?;
        self.chat(session).await
    }

    pub(super) fn conversation(&self, session: &str) -> Box<dyn Conversation> {
        Box::new(ChatConversation {
            h: self.clone(),
            session: session.into(),
        })
    }

    pub async fn end(&self, ctx: &CancelCtx, ending: Ending) {
        let session = &ending.session;
        let chat = match self.chat(session).await {
            Ok(chat) => chat,
            Err(err) => {
                let line = format!("{}: end chat {session}: {err}", self.id());
                return self.host().logf(&line);
            }
        };
        if let Err(err) = chat.recover(ctx).await {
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
                || session.kind != Kind::Chat.as_str()
                || sessions.remote(&session.id).await
            {
                continue;
            }
            if let Err(err) = self.recover_chat(ctx, &session.id).await {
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
            ..TurnEvent::default()
        };
        let host = self.host();
        let from = Reporter::Session(session.into());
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
        if !chat.recover(ctx).await? {
            chat.report_usage().await;
        }
        chat.claim(ctx).await?;
        chat.go_on(ctx).await?;
        chat.report_rested().await?;
        chat.sync_compact_timer(ctx).await;
        chat.drain_rings().await;
        Ok(())
    }

    pub async fn timeline(&self, session: &str) -> Result<courier::Source, Error> {
        let chat = self.held_chat(session).await?;
        self.read_go_back().await;
        let h = self.clone();
        let compact_threshold = move |id: &str, model: &str, window: i64| {
            if id == h.id()
                && let Some(at) = h.connections().and_then(|c| c.compact_at(model))
            {
                return window.min(at);
            }
            chatdef::compact_threshold(id, model, window)
        };
        let permission = |id: &str, picked: &str| {
            let def = chatdef::of(id)?;
            let modes = def.permission_modes().into_iter();
            Some(ChatPermission {
                mode: def.permission_mode(picked).into(),
                modes: modes.map(str::to_string).collect(),
            })
        };
        let h = self.clone();
        let goes_back = move |id: &str| h.goes_back(id);
        let h = self.clone();
        let shows_branches = move || *h.0.go_back_on.lock();
        let harnesses = Harnesses {
            compact_threshold: Some(Arc::new(compact_threshold)),
            permission: Some(Arc::new(permission)),
            goes_back: Some(Arc::new(goes_back)),
            shows_branches: Some(Arc::new(shows_branches)),
        };
        Ok(timeline::source(chat.log.clone(), session, harnesses))
    }

    pub async fn rows(&self, session: &str, query: RowsQuery) -> Result<RawJson, Error> {
        let chat = self.held_chat(session).await?;
        self.read_go_back().await;
        let (log, goes_back) = match (query.aside, query.place) {
            (Some(go_back), _) => {
                let deck = chat.store.deck(session, go_back).await?;
                let none = || format!("this chat has no go-back {go_back}");
                (deck.ok_or_else(none)?, None)
            }
            (None, Some(place)) => {
                let branch = chat.store.branch(session, place).await?;
                let none = || format!("this chat has no place {place}");
                (branch.ok_or_else(none)?, None)
            }
            (None, None) => {
                let head = chat.log.head().await?;
                (chat.log.clone(), self.goes_back(active_harness(&head)))
            }
        };
        let query = Query {
            from: query.from.unwrap_or_default(),
            to: query.to.unwrap_or_default(),
            limit: query.limit.unwrap_or_default(),
            work: query.work.unwrap_or_default(),
            waiting: query.waiting,
            goes_back,
            branches: *self.0.go_back_on.lock(),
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

    pub async fn bring_back(
        &self,
        ctx: &CancelCtx,
        session: &str,
        request: &str,
        go_back: i64,
    ) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        if chat.log.has_tree() {
            return Err(OLD_CLIENT.into());
        }
        if self.def().goes_back.is_none() {
            return Err(self.cannot_go_back());
        }
        chat.require_files_return(ctx, go_back).await?;
        let asked = chatlog::GoBack {
            to: go_back,
            swap: true,
            request_id: request.into(),
            ..chatlog::GoBack::default()
        };
        let input = chatlog::Input {
            id: format!("bring-back/{request}"),
            author: self.person().await,
            go_back: Some(asked),
            ..chatlog::Input::default()
        };
        chat.keep_go_back(ctx, input).await
    }

    pub async fn tree(&self, session: &str) -> Result<ChatTree, Error> {
        let chat = self.held_chat(session).await?;
        self.require_branches(&chat).await?;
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

    /// The entry that names those turns, when the chat goes back in that way.
    pub(super) async fn note_point(&self, chat: &Chat, of: NoteOf) -> Result<i64, Error> {
        match of {
            NoteOf::Message(_) if chat.log.has_tree() => Err(OLD_CLIENT.into()),
            NoteOf::Message(message) => Ok(message),
            NoteOf::Place(place) => {
                self.require_branches(chat).await?;
                Ok(place)
            }
        }
    }

    async fn require_branches(&self, chat: &Chat) -> Result<(), Error> {
        self.read_go_back().await;
        match chat.log.has_tree() && *self.0.go_back_on.lock() {
            true => Ok(()),
            false => Err(NO_BRANCHES.into()),
        }
    }

    pub async fn point_files(
        &self,
        ctx: &CancelCtx,
        session: &str,
        of: FilesOf,
    ) -> Result<ChatPointFiles, Error> {
        let chat = self.held_chat(session).await?;
        let FilesOf::Message(point) = of else {
            self.require_branches(&chat).await?;
            return chat.moves(ctx, of).await;
        };
        self.require_way_back(&chat, point).await?;
        let preview = chat.preview_files(ctx, point).await?;
        let files = preview.restored;
        Ok(ChatPointFiles {
            changes: files.changed.len() as i64,
            added: preview.added,
            removed: preview.removed,
            left_out: (files.left_out.len() + files.kept.len()) as i64,
            ..ChatPointFiles::default()
        })
    }

    pub async fn file_diff(
        &self,
        ctx: &CancelCtx,
        session: &str,
        of: FilesOf,
        path: &str,
    ) -> Result<ChatFileDiff, Error> {
        let chat = self.held_chat(session).await?;
        self.require_branches(&chat).await?;
        chat.file_diff(ctx, of, path).await
    }

    async fn require_way_back(&self, chat: &Chat, point: i64) -> Result<(), Error> {
        if chat.log.has_tree() {
            return Err(OLD_CLIENT.into());
        }
        let is_marked = matches!(chat.log.mark_before(point).await, Ok(Some(_)));
        match self.def().goes_back.is_some() || is_marked {
            true => Ok(()),
            false => Err(self.cannot_go_back()),
        }
    }

    fn cannot_go_back(&self) -> Error {
        let name = &self.def().harness.display_name;
        format!("{name} chats cannot go back").into()
    }

    pub async fn approve(
        &self,
        ctx: &CancelCtx,
        session: &str,
        call: &str,
        approval: Approval,
    ) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        chat.approve(ctx, call, approval).await
    }

    pub async fn hear(&self, ctx: &CancelCtx, session: &str) -> Result<(), Error> {
        self.chat(session).await?.hear(ctx).await
    }

    pub async fn send(&self, ctx: &CancelCtx, session: &str, text: String) -> Result<bool, Error> {
        self.chat(session).await?.send(ctx, text).await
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

fn active_harness(head: &Head) -> &str {
    match head.desired.harness.is_empty() {
        true => &head.applied.harness,
        false => &head.desired.harness,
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

    async fn try_deliver(&self, ctx: &CancelCtx, input: Input) -> Result<Custody, Error> {
        let chat = self.h.held_chat(&self.session).await?;
        match input.back_to.clone() {
            Some(to) if !to.is_place => return self.go_back(ctx, &chat, to, input).await,
            Some(to) if !self.knows(&chat, &input).await? => {
                if let Some(refused) = self.refused(ctx, &chat, &input).await? {
                    return Ok(refused);
                }
                if let Err(err) = self.h.require_branches(&chat).await {
                    return Ok(rejected(&err));
                }
                if to.entry != chat.log.place().await? {
                    return self.go_on(ctx, &chat, to, input).await;
                }
                if to.restore_files || !to.note.is_empty() {
                    return Ok(rejected(&STAYS_THERE.into()));
                }
            }
            Some(_) => return Ok(self.taken(TurnUse::Queue)),
            None => {}
        }
        if let Some(refused) = self.refused(ctx, &chat, &input).await? {
            return Ok(refused);
        }
        let users = input.voice == Voice::User;
        let the_persons = users && input.ring.is_none();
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
        let mut batch = Batch {
            cancel_holds: took == TurnUse::Interrupt,
            stopped_at: the_persons.then_some(0),
            ..Batch::default()
        };
        if (the_persons || !input.ask.is_empty()) && chat.should_compact_before_send().await {
            batch
                .inputs
                .push(InputChange::Take(Box::new(chatlog::Input {
                    id: format!("return/{}", input.id),
                    author: attn_author(),
                    turn: TurnUse::Queue,
                    compact: CompactTrigger::RETURN,
                    ..chatlog::Input::default()
                })));
        }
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
                ..chatlog::Input::default()
            })));
        if ring {
            chat.beside.drop_question(GOT_MESSAGE);
            chat.start_batch(ctx, None, batch).await?;
            chat.disarm_compact_timer().await;
        } else {
            chat.keep_and_serve(ctx, batch, input.send_anyway).await?;
        }
        Ok(self.taken(took))
    }

    /// Whether the chat took the input before.
    async fn knows(&self, chat: &Chat, input: &Input) -> Result<bool, Error> {
        let mut known = chat.log.inputs_with_prefix(&input.id).await?.into_iter();
        Ok(known.any(|known| known.id == input.id))
    }

    async fn go_back(
        &self,
        ctx: &CancelCtx,
        chat: &Arc<Chat>,
        to: BackTo,
        input: Input,
    ) -> Result<Custody, Error> {
        if let Err(err) = self.h.require_way_back(chat, to.entry).await {
            return Ok(rejected(&err));
        }
        self.leave_for(ctx, chat, to, input).await
    }

    /// Goes on from a place that the live branch does not end with.
    async fn go_on(
        &self,
        ctx: &CancelCtx,
        chat: &Arc<Chat>,
        to: BackTo,
        input: Input,
    ) -> Result<Custody, Error> {
        if let Err(err) = chat.log.require_way(to.entry).await {
            return Ok(rejected(&for_the_person(err)));
        }
        self.leave_for(ctx, chat, to, input).await
    }

    async fn leave_for(
        &self,
        ctx: &CancelCtx,
        chat: &Arc<Chat>,
        to: BackTo,
        input: Input,
    ) -> Result<Custody, Error> {
        if to.restore_files
            && let Err(err) = chat.preview_files(ctx, to.entry).await
        {
            return Ok(rejected(&err));
        }
        chat.clear_start_refusal();
        let asked = chatlog::GoBack {
            to: to.entry,
            request_id: to.request_id,
            note: to.note,
            files: to.restore_files,
            ..chatlog::GoBack::default()
        };
        let input = chatlog::Input {
            id: input.id,
            author: self.h.person().await,
            text: input.text,
            pictures: chat.log.keep_pictures(input.pictures).await?,
            turn: TurnUse::Queue,
            ask: input.ask,
            shown: input.shown,
            go_back: Some(asked),
            ..chatlog::Input::default()
        };
        match chat.keep_go_back(ctx, input).await.map_err(for_the_person) {
            Err(err) if cause::<CannotGoBack>(&*err).is_some() => Ok(rejected(&err)),
            kept => kept.map(|()| self.taken(TurnUse::Queue)),
        }
    }

    async fn try_compact(&self, ctx: &CancelCtx, input: Input) -> Result<Custody, Error> {
        let chat = self.h.held_chat(&self.session).await?;
        if let Some(refused) = self.refused(ctx, &chat, &input).await? {
            return Ok(refused);
        }
        let the_persons = input.voice == Voice::User && input.ring.is_none();
        if the_persons {
            chat.clear_start_refusal();
        }
        let batch = Batch {
            inputs: vec![InputChange::Take(Box::new(chatlog::Input {
                id: input.id,
                author: attn_author(),
                turn: TurnUse::Queue,
                compact: CompactTrigger::REQUEST,
                ..chatlog::Input::default()
            }))],
            stopped_at: the_persons.then_some(0),
            ..Batch::default()
        };
        chat.keep_and_serve(ctx, batch, input.send_anyway).await?;
        Ok(self.taken(TurnUse::Queue))
    }
}

impl Chat {
    /// Once the chat has the input, an agent that does not start shows in the chat and refuses nothing.
    async fn keep_and_serve(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        batch: Batch,
        send_anyway: bool,
    ) -> Result<(), Error> {
        self.beside.drop_question(GOT_MESSAGE);
        let _ = self.sync_desired().await;
        let allowed: Vec<_> = batch
            .inputs
            .iter()
            .filter_map(|change| match change {
                InputChange::Take(input) if send_anyway => Some(input.id.clone()),
                _ => None,
            })
            .collect();
        self.allow(&allowed);
        if let Err(why) = self.commit(ctx, batch).await {
            self.forget_allowed(&allowed);
            return Err(why);
        }
        self.disarm_compact_timer().await;
        let _ = self.serve(ctx).await;
        Ok(())
    }

    /// Keeps an input that takes the chat back once what runs has stopped.
    async fn keep_go_back(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        input: chatlog::Input,
    ) -> Result<(), Error> {
        let batch = Batch {
            inputs: vec![InputChange::Take(Box::new(input))],
            cancel_holds: true,
            stopped_at: Some(0),
            ..Batch::default()
        };
        self.keep_and_serve(ctx, batch, false).await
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
        let read = async { (self.0.deps.log)().await?.chat(session).head().await };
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
                checked.insert(asked.clone(), self.has_log(&asked.session).await);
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
