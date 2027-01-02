//! Carries a chat over the attnx server of its profile. The chat speaks protocol 1, as with an attnx of its own, and this
//! turns each line into protocol 2 and back.

use std::collections::{HashSet, VecDeque};
use std::future::ready;
use std::sync::{Arc, Weak};

use attn_harness::Error;
use attn_harness::harness::chat_anchor;
use attn_rt::{CancelCtx, gojson, random};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use super::link::Link;
use super::registry::Registry;
use super::server::{ProfileServers, Running};
use super::state::{Config, Saved};
use super::wire::PROTOCOL_VERSION;
use super::wire_v2::{Actor, Fork, ServerCommand, Subject};
use crate::chat::{
    AgentTransport, Chat, HarnessHostTransport, LiveAgent, LiveWatch, Spawning, Started, StopKind,
    TransportEvent, TransportLine, TransportRead, Written, journal_of, millis_of,
};

/// What the journal of an agent on a profile's server goes by, in the place of the host of its own process.
const ON_SERVER: &str = "server";
const DECIDE: &str = "decide";
const ASK_BESIDE: &str = "askBeside";

/// Starts a chat on the server of its profile when that is on and the program has one, and as an attnx of its own
/// otherwise. An agent that runs stays where it was started.
pub(super) struct Routed {
    pub(super) own: HarnessHostTransport,
    pub(super) servers: Arc<ProfileServers>,
}

fn on_server(journal: &str) -> Option<&str> {
    journal_of(journal).and_then(|(host, agent)| (host == ON_SERVER).then_some(agent))
}

impl AgentTransport for Routed {
    fn start<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        spawning: Spawning,
    ) -> BoxFuture<'a, Result<Started, Error>> {
        Box::pin(async move {
            if !self.servers.take_chats(ctx).await? {
                return self.own.start(ctx, chat, spawning).await;
            }
            let id = spawning.agent.clone();
            let profile = profile_of(chat).await?;
            let spawning = Spawning {
                in_server: true,
                ..spawning
            };
            let spawn = chat.mapper().spawn(ctx, spawning).await?;
            let server = self.servers.ensure(ctx, &profile).await?;
            let agent = ServerAgent::new(&self.servers, server, chat, id, 0);
            agent.talk.lock().only_looks = agent.server.state.only_looks_at(chat.id());
            agent.attach();
            Ok(Started {
                agent,
                out: spawn.out,
                state: spawn.state,
                applied: spawn.applied,
                lost_session: spawn.lost_session,
            })
        })
    }

    fn open<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        journal: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LiveAgent>>, Error>> {
        Box::pin(async move {
            let Some(id) = on_server(journal) else {
                return self.own.open(ctx, chat, journal).await;
            };
            let server = self.server_of(chat, id).await?;
            if let Some(agent) = server.state.agent(id) {
                return Ok(Some(agent as Arc<dyn LiveAgent>));
            }
            let head = chat.log().head().await?;
            let is_over = head.journal.host != journal || head.journal_ended == journal;
            let agent =
                ServerAgent::new(&self.servers, server, chat, id.into(), head.journal.offset);
            if is_over {
                agent.talk.lock().is_gone = true;
                return Ok(Some(agent));
            }
            let saved = Saved::decode(&chat.log().state().await?)?;
            let stream = Config::at(&head).stream;
            {
                let mut talk = agent.talk.lock();
                talk.running = saved.stream.running;
                if saved.opened {
                    (talk.is_open, talk.conversation) = (true, stream.conversation);
                    talk.after = stream.after;
                }
            }
            agent.attach();
            let has_more = saved.stream.running || !chat.log().outbox().await?.is_empty();
            if has_more || self.servers.is_live(&agent.server).await {
                agent.bring_server();
            } else {
                agent.exited(0, "");
            }
            Ok(Some(agent))
        })
    }

    fn stop<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        journal: &'a str,
        how: StopKind,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let Some(id) = on_server(journal) else {
                return self.own.stop(ctx, chat, journal, how).await;
            };
            let server = self.server_of(chat, id).await?;
            let Some(agent) = server.state.agent(id) else {
                return Ok(());
            };
            if how == StopKind::Stop {
                if server.state.goes_on(&agent) && !only_rests(chat).await? {
                    agent.hush();
                    let conversation = agent.talk.lock().conversation;
                    self.servers.halt(ctx, &server, conversation).await?;
                }
                agent.exited(0, "");
            } else {
                agent.let_go();
            }
            Ok(())
        })
    }

    fn fence<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        journal: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let Some(id) = on_server(journal) else {
                return self.own.fence(ctx, chat, journal).await;
            };
            let server = self.server_of(chat, id).await?;
            let agent = server.state.agent(id);
            let conversation = match &agent {
                Some(agent) => {
                    agent.hush();
                    let mut talk = agent.talk.lock();
                    if let Some(why) = talk.goes_on_because.take() {
                        return Err(why.into());
                    }
                    talk.conversation
                }
                None => {
                    let head = chat.log().head().await?;
                    Config::at(&head).stream.conversation
                }
            };
            let fenced = fence(ctx, &self.servers, &server, conversation).await;
            if let (Err(why), Some(agent)) = (&fenced, agent) {
                agent.went_down(why);
            }
            Ok(fenced?)
        })
    }
}

/// Whether only the agent of an open chat ends, which had nothing to do. A run that attnx began meanwhile goes on.
async fn only_rests(chat: &Chat) -> Result<bool, Error> {
    let is_open = chat.host().sessions().get(chat.id()).await.is_some();
    let ending = chat.log().head().await?.ending;
    Ok(is_open && ending.is_some_and(|ending| !ending.again))
}

impl Routed {
    /// The server that has the agent. A chat that was closed has no session any more to tell its profile.
    async fn server_of(&self, chat: &Chat, agent: &str) -> Result<Running, Error> {
        match self.servers.server_with(agent) {
            Some(server) => Ok(server),
            None => Ok(self.servers.server(&profile_of(chat).await?)),
        }
    }
}

/// Has the server do nothing more with the words of the conversation, or says why they stay there.
async fn fence(
    ctx: &CancelCtx,
    servers: &Arc<ProfileServers>,
    server: &Running,
    conversation: i64,
) -> Result<(), String> {
    let halted = servers.halt(ctx, server, conversation).await;
    halted.map_err(|err| {
        format!(
            "Attnx did not stop and may still act on your last messages, so attn did not return them to the message box. Send a message to try again. ({err})"
        )
    })
}

pub(super) async fn profile_of(chat: &Chat) -> Result<String, Error> {
    let session = chat.host().sessions().get(chat.id()).await;
    let session = session.ok_or_else(|| format!("chat {} has no session", chat.id()))?;
    Ok(session.profile_id.to_string())
}

/// The agent of one chat on the server, which other chats use at the same time.
pub(super) struct ServerAgent {
    id: String,
    actor: Actor,
    servers: Arc<ProfileServers>,
    server: Running,
    talk: Mutex<Talk>,
    woken: Notify,
    this: Weak<ServerAgent>,
}

/// What the chat and the server said to each other.
#[derive(Default)]
struct Talk {
    /// Zero until the server has created it.
    conversation: i64,
    after: i64,
    is_open: bool,
    /// Whether this connection made the conversation, so that the registry may not have it yet.
    is_new: bool,
    /// Whether this connection follows the conversation, and whether it has all of it.
    is_followed: bool,
    is_caught_up: bool,
    /// attn takes the conversation out of its archive, until the registry says that it is out.
    is_restoring: bool,
    /// attn reads the conversation on by itself, so it stays in its archive until the chat has words for it.
    only_looks: bool,
    running: bool,
    /// The keys that were known when the chat last gave the server words.
    credentials: u64,
    asking: HashSet<String>,
    programs: HashSet<i64>,
    sent: VecDeque<Sent>,
    lines: VecDeque<TransportLine>,
    end: i64,
    /// Nothing more goes to the server, as the words may go back to the person.
    is_hushed: bool,
    has_ended: bool,
    is_gone: bool,
    /// Why the server does not come back.
    down: Option<String>,
    /// Why the conversation could not be stopped, for the chat that is about to ask for that.
    goes_on_because: Option<String>,
}

struct Sent {
    seq: i64,
    request: String,
    what: What,
    is_on_its_way: bool,
    is_done: bool,
}

impl Sent {
    fn is_waiting_words(&self) -> bool {
        let is_words = matches!(&self.what, What::Work(operation) if op(operation) == "submit");
        is_words && !self.is_on_its_way && !self.is_done
    }

    fn fork(&self) -> Option<Fork> {
        match self.what {
            What::Open { fork, .. } => fork,
            What::Work(_) => None,
        }
    }
}

enum What {
    /// Opens a conversation, or one that goes on from a place in another.
    Open { setup: Value, fork: Option<Fork> },
    /// The operation, as the server reads it.
    Work(Map<String, Value>),
}

gojson::from_json! {
    /// What this side has to know of a frame. The chat reads the whole.
    struct Frame {
        #[serde(rename = "type")]
        kind: String,

        id: FrameId,
        item: FrameItem,
        request: String,
        after: i64,
        working: bool,
    }

    struct FrameItem {
        kind: String,
        status: String,
    }

    struct UsageFrame {
        id: i64,
        provider: String,
        model: String,
        attempt: i64,
        end: String,
        milliseconds: i64,
        billing: Billing,
        |
        usage,
    }

    struct Billing {
        payer: String,
        #[serde(rename = "listCost")]
        list_cost: Option<f64>,
        cost: Option<f64>,
    }
}

/// The ID of an item, which is text, or of a usage record, which is a number.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(untagged)]
enum FrameId {
    Item(String),
    Entry(#[expect(dead_code, reason = "read only to tell the two apart")] i64),
    #[default]
    None,
}

impl Talk {
    fn push(&mut self, at: i64, event: TransportEvent) {
        if self.has_ended {
            return;
        }
        self.has_ended = matches!(event, TransportEvent::Exited { .. });
        self.end += 1;
        let end = self.end;
        self.lines.push_back(TransportLine { at, event, end });
    }

    fn say(&mut self, at: i64, text: impl Into<Vec<u8>>) {
        let text = text.into();
        let unterminated = false;
        self.push(at, TransportEvent::FromAgent { text, unterminated });
    }

    /// Tells the chat up to which of its lines the server has carried them out.
    fn settle(&mut self, at: i64) {
        let mut seq = 0;
        while self.sent.front().is_some_and(|sent| sent.is_done) {
            seq = self.sent.pop_front().map_or(seq, |sent| sent.seq);
        }
        if seq > 0 {
            self.push(at, TransportEvent::Passed { seq });
        }
    }

    fn is_quiet(&self) -> bool {
        self.has_ended || self.is_gone || self.is_hushed
    }

    /// The server has no such conversation of the chat.
    fn lose(&mut self, at: i64, conversation: i64) {
        let lost = json!({"type": "lost", "conversation": conversation});
        self.say(at, lost.to_string());
        (self.is_followed, self.running, self.is_hushed) = (false, false, true);
        self.sent.clear();
    }

    fn forks_from(&self) -> Option<i64> {
        let first = self.opening().filter(|sent| !sent.is_on_its_way)?;
        let fork = first.fork().filter(|_| self.conversation == 0);
        fork.map(|fork| fork.from)
    }

    fn opening(&self) -> Option<&Sent> {
        let first = self.sent.front();
        first.filter(|sent| matches!(sent.what, What::Open { .. }))
    }
}

/// The place in a conversation that a chat goes on from.
type Place = (i64, i64);

/// The line of the chat as the server is to have it, and the place in its own conversation that it opens.
fn read_line(agent: &str, seq: i64, line: &str) -> Result<(String, What, Option<Place>), Error> {
    let mut command: Map<String, Value> = serde_json::from_str(line)?;
    let kind = command.remove("type");
    let kind = kind.as_ref().and_then(Value::as_str).unwrap_or_default();
    let number = |name: &str| {
        command
            .get(name)
            .and_then(Value::as_i64)
            .unwrap_or_default()
    };
    let own = format!("{agent}/{seq}");
    if kind == "open" {
        let is_fork = command.get("fork").and_then(Value::as_bool) == Some(true);
        let (from, after) = (number("conversation"), number("after"));
        let what = What::Open {
            fork: is_fork.then_some(Fork { from, after }),
            setup: command.remove("setup").unwrap_or_default(),
        };
        let own = (!is_fork && from > 0).then_some((from, after));
        return Ok((agent.into(), what, own));
    }
    let request = command.remove("request");
    let request = request.as_ref().and_then(Value::as_str).unwrap_or(&own);
    let mut request = request.to_string();
    if kind == "withdraw" {
        let original = std::mem::replace(&mut request, own);
        command.insert("originalRequest".into(), original.into());
    }
    if kind == DECIDE && command.get("decision").is_some_and(|to| to == "refuse") {
        command.entry("words").or_insert_with(|| "".into());
    }
    command.insert("op".into(), kind.into());
    Ok((request, What::Work(command), None))
}

fn op(operation: &Map<String, Value>) -> &str {
    operation
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

impl ServerAgent {
    fn new(
        servers: &Arc<ProfileServers>,
        server: Running,
        chat: &Chat,
        id: String,
        end: i64,
    ) -> Arc<ServerAgent> {
        Arc::new_cyclic(|this| ServerAgent {
            id,
            actor: Actor {
                session: chat.id().into(),
                anchor: chat_anchor(chat.id()).to_string(),
            },
            servers: servers.clone(),
            server,
            talk: Mutex::new(Talk {
                end,
                credentials: servers.attnx.connections.credentials(),
                ..Talk::default()
            }),
            woken: Notify::new(),
            this: this.clone(),
        })
    }

    fn this(&self) -> Arc<ServerAgent> {
        self.this.upgrade().expect("it is borrowed from there")
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn conversation(&self) -> i64 {
        self.talk.lock().conversation
    }

    pub(super) fn is_of(&self, session: &str) -> bool {
        self.actor.session == session
    }

    fn at(&self) -> i64 {
        millis_of(self.servers.attnx.host.clock().wall())
    }

    fn change<T>(&self, change: impl FnOnce(&mut Talk, i64) -> T) -> T {
        let at = self.at();
        let changed = change(&mut self.talk.lock(), at);
        self.woken.notify_one();
        changed
    }

    /// Has the server know of the agent, and goes on with it over the connection there is.
    fn attach(&self) {
        self.server.state.hold(&self.this());
        if let Some(link) = self.server.state.link() {
            self.linked(&link);
        }
    }

    /// Whether the chat still waits for something of the server.
    pub(super) fn is_unfinished(&self) -> bool {
        let talk = self.talk.lock();
        !talk.has_ended && !talk.is_gone && (talk.running || !talk.sent.is_empty())
    }

    /// Whether the chat has all that the conversation did, and asks nothing more of it.
    pub(super) fn is_at_rest(&self) -> bool {
        let talk = self.talk.lock();
        talk.is_caught_up && !talk.running && !talk.is_restoring && talk.sent.is_empty()
    }

    pub(super) fn follows(&self, subject: Subject) -> bool {
        let talk = self.talk.lock();
        !talk.has_ended
            && match subject {
                Subject::Conversation(id) => talk.is_followed && talk.conversation == id,
                Subject::Program(id) => talk.programs.contains(&id),
            }
    }

    /// Whether the chat goes on in that conversation, or from a place in it.
    pub(super) fn opens_from(&self, subject: Subject) -> bool {
        let talk = self.talk.lock();
        let fork = talk.opening().and_then(Sent::fork);
        let forks_from = fork.map(|fork| Subject::Conversation(fork.from));
        drop(talk);
        forks_from == Some(subject)
            || (matches!(subject, Subject::Conversation(_)) && self.follows(subject))
    }

    /// Has the server do nothing more for the chat, and the chat hear nothing of what it still does.
    pub(super) fn hush(&self) {
        self.talk.lock().is_hushed = true;
    }

    /// Goes on over a new connection, which knows nothing of the one before it.
    pub(super) fn linked(&self, link: &Arc<Link>) {
        {
            let mut talk = self.talk.lock();
            (talk.is_new, talk.is_followed, talk.is_caught_up) = (false, false, false);
            talk.down = None;
            talk.programs.clear();
            talk.sent
                .iter_mut()
                .for_each(|sent| sent.is_on_its_way = false);
        }
        self.go_on(link);
    }

    pub(super) fn registry_changed(&self, link: &Arc<Link>) {
        let conversation = self.conversation();
        let unreadable = |registry: &Registry| registry.unreadable(conversation).map(String::from);
        if let Some(Some(why)) = self.server.state.registry(unreadable) {
            return self.follow_ended(Subject::Conversation(conversation), &why);
        }
        let is_archived = |registry: &Registry| registry.is_archived(conversation);
        if self.server.state.registry(is_archived) == Some(false) {
            self.talk.lock().is_restoring = false;
        }
        self.go_on(link);
    }

    fn go_on(&self, link: &Arc<Link>) {
        let state = &self.server.state;
        let mut talk = self.talk.lock();
        if talk.is_quiet() {
            return;
        }
        let chat = &self.actor.session;
        if let Some(from) = talk.forks_from() {
            match state.registry(|registry| registry.is_of(from, chat)) {
                None => return,
                Some(true) => {}
                Some(false) => {
                    talk.lose(self.at(), from);
                    return self.woken.notify_one();
                }
            }
        }
        if talk.conversation == 0 {
            return self.create(link, &mut talk);
        }
        let conversation = talk.conversation;
        if !talk.is_followed {
            let known = state.registry(|registry| {
                let is_own = talk.is_new || registry.is_of(conversation, chat);
                is_own.then(|| registry.is_archived(conversation))
            });
            match known {
                None => return,
                Some(None) => {
                    talk.lose(self.at(), conversation);
                    return self.woken.notify_one();
                }
                Some(Some(is_archived)) => self.follow(link, &mut talk, is_archived),
            }
        }
        if talk.is_caught_up {
            let programs = state.registry(|registry| registry.programs_of(conversation));
            for program in programs.unwrap_or_default() {
                if talk.programs.insert(program) {
                    link.send(ServerCommand::FollowProgram { program }.encode());
                }
            }
        }
        self.send_due(link, &mut talk);
    }

    fn take_line(&self, seq: i64, line: &str) -> Result<Written, Error> {
        let (request, what, own) = read_line(&self.id, seq, line)?;
        {
            let mut talk = self.talk.lock();
            if talk.has_ended || talk.is_gone {
                return Ok(Written::Closed);
            }
            if talk.sent.back().is_some_and(|last| last.seq >= seq) {
                return Ok(Written::Sent);
            }
            let is_done = talk.is_open && matches!(what, What::Open { .. });
            if let Some(own) = own.filter(|_| !talk.is_open) {
                (talk.conversation, talk.after) = own;
            }
            talk.sent.push_back(Sent {
                seq,
                request,
                what,
                is_on_its_way: false,
                is_done,
            });
        }
        match self.server.state.link() {
            Some(link) => self.go_on(&link),
            None => self.bring_server(),
        }
        Ok(Written::Sent)
    }

    fn create(&self, link: &Link, talk: &mut Talk) {
        let Some(first) = talk.sent.front_mut().filter(|sent| !sent.is_on_its_way) else {
            return;
        };
        if let What::Open { setup, fork } = &first.what {
            first.is_on_its_way = true;
            let (request, actor, fork) = (&first.request, &self.actor, *fork);
            let create = ServerCommand::Create {
                request,
                setup,
                actor,
                fork,
            };
            link.send(create.encode());
        }
    }

    fn follow(&self, link: &Link, talk: &mut Talk, is_archived: bool) {
        let (conversation, actor) = (talk.conversation, &self.actor);
        let is_resumed = talk.opening().is_some() && !talk.only_looks;
        if is_archived && (talk.is_restoring || is_resumed) {
            self.restore(link, talk);
        }
        let setup = talk.opening().map(|sent| match &sent.what {
            What::Open { setup, .. } => setup,
            What::Work(_) => unreachable!("it opens a conversation"),
        });
        let follow = ServerCommand::Follow {
            conversation,
            after: (talk.after > 0).then_some(talk.after),
            setup,
            actor,
        };
        link.send(follow.encode());
        talk.is_followed = true;
    }

    fn restore(&self, link: &Link, talk: &mut Talk) {
        talk.is_restoring = true;
        let conversation = talk.conversation;
        let state = &self.server.state;
        let name = state.registry(|registry| registry.new_name_for(conversation));
        let mut operation = Map::from_iter([("op".to_string(), Value::from("restore"))]);
        if let Some(name) = name.flatten() {
            operation.insert("name".into(), name.into());
        }
        let restore = ServerCommand::Work {
            subject: Subject::Conversation(conversation),
            request: &format!("{}/restore/{}", self.id, random::hex(8)),
            operation: &operation,
        };
        link.send(restore.encode());
    }

    fn send_due(&self, link: &Link, talk: &mut Talk) {
        if !talk.is_open || !talk.is_followed {
            return;
        }
        let conversation = talk.conversation;
        let has_words = talk.sent.iter().any(Sent::is_waiting_words);
        let is_archived = |registry: &Registry| registry.is_archived(conversation);
        if has_words && self.server.state.registry(is_archived) == Some(true) {
            self.restore(link, talk);
        }
        let (is_caught_up, asking) = (talk.is_caught_up, &talk.asking);
        let credentials = self.servers.attnx.connections.credentials();
        for sent in &mut talk.sent {
            let What::Work(operation) = &mut sent.what else {
                continue;
            };
            if sent.is_on_its_way || sent.is_done {
                continue;
            }
            let mut subject = Subject::Conversation(conversation);
            if op(operation) == DECIDE {
                let call = operation.get("call").and_then(Value::as_str);
                let call = call.unwrap_or_default().to_string();
                let state = &self.server.state;
                match state.registry(|registry| registry.holder(conversation, &call)) {
                    Some(Some((holder, task))) => {
                        subject = holder;
                        operation.insert("task".into(), task.into());
                    }
                    Some(None) if is_caught_up && !asking.contains(&call) => {
                        sent.is_done = true;
                        continue;
                    }
                    _ => continue,
                }
            }
            if op(operation) == "submit" {
                talk.credentials = credentials;
            }
            let request = &sent.request;
            let work = ServerCommand::Work {
                subject,
                request,
                operation,
            };
            link.send(work.encode());
            sent.is_on_its_way = true;
        }
        talk.settle(self.at());
    }

    pub(super) fn created(&self, link: &Arc<Link>, conversation: i64) {
        {
            let mut talk = self.talk.lock();
            let fork = talk.opening().and_then(Sent::fork);
            (talk.conversation, talk.is_new) = (conversation, true);
            talk.after = fork.map_or(0, |fork| fork.after);
        }
        self.go_on(link);
    }

    /// The server does not open the conversation as asked.
    pub(super) fn refused(&self, why: &str) {
        self.change(|talk, at| {
            if !talk.is_hushed {
                talk.say(at, json!({"type": "refused", "why": why}).to_string());
            }
        });
    }

    pub(super) fn answered(&self, link: &Arc<Link>, request: &str, accepted: bool, why: &str) {
        self.change(|talk, at| {
            let mut waiting = talk.sent.iter_mut();
            let Some(sent) = waiting.find(|sent| sent.is_on_its_way && sent.request == request)
            else {
                return;
            };
            let op = match &sent.what {
                What::Work(operation) => op(operation).to_string(),
                What::Open { .. } => return,
            };
            sent.is_done = !(accepted && op == ASK_BESIDE);
            let said = match &op[..] {
                _ if accepted => None,
                "submit" | "compact" => {
                    Some(json!({"type": "rejected", "request": request, "why": why}))
                }
                ASK_BESIDE => Some(
                    json!({"type": "beside", "request": request, "status": "failed", "why": why}),
                ),
                _ => Some(json!({"type": "refused", "why": why})),
            };
            if let Some(said) = said {
                talk.say(at, said.to_string());
            }
            talk.settle(at);
        });
        self.go_on(link);
    }

    /// Hands the chat a frame of its conversation, or of a program of it.
    pub(super) fn frame(&self, link: &Arc<Link>, subject: Subject, text: &str) {
        let frame: Frame = gojson::read(text.as_bytes()).unwrap_or_default();
        let is_program = matches!(subject, Subject::Program(_));
        let state = &self.server.state;
        self.change(|talk, at| {
            if let (FrameId::Item(id), "call") = (&frame.id, &frame.item.kind[..]) {
                match frame.item.status == "asking" {
                    true => talk.asking.insert(id.clone()),
                    false => talk.asking.remove(id),
                };
            }
            match &frame.kind[..] {
                "item" | "text" if is_program => {}
                _ if is_program => return,
                "skills" if !talk.is_open => {
                    let models = state.models();
                    let conversation = talk.conversation;
                    let opened = format!(
                        r#"{{"type":"opened","protocol":{PROTOCOL_VERSION},"conversation":{conversation},"models":{models}}}"#
                    );
                    talk.say(at, opened);
                    for problem in state.problems() {
                        talk.say(at, problem);
                    }
                    talk.is_open = true;
                    if let Some(first) = talk.sent.front_mut() {
                        first.is_done = true;
                    }
                    talk.settle(at);
                }
                "position" => talk.after = frame.after,
                "status" => (talk.running, talk.is_caught_up) = (frame.working, true),
                "beside" => {
                    let mut waiting = talk.sent.iter_mut();
                    if let Some(sent) = waiting.find(|sent| sent.request == frame.request) {
                        sent.is_done = true;
                    }
                }
                "usageRecord" => {
                    if let Some(said) = usage_event(text) {
                        talk.say(at, said);
                    }
                    return;
                }
                _ => {}
            }
            talk.say(at, text);
            talk.settle(at);
        });
        if matches!(&frame.kind[..], "skills" | "status" | "item") {
            self.go_on(link);
        }
        if frame.kind == "status" {
            let conversation = self.conversation();
            let is_archived = |registry: &Registry| registry.is_archived(conversation);
            if state.registry(is_archived) == Some(true) {
                state.is_due(conversation);
                self.servers.settle_soon(&self.server);
            }
            self.servers.look_for_quiet(&self.server);
        }
    }

    /// Hands the chat a line that is for every chat.
    pub(super) fn pass_on(&self, line: &[u8]) {
        self.change(|talk, at| {
            if talk.is_open {
                talk.say(at, line);
            }
        });
    }

    pub(super) fn lost(&self) {
        self.change(|talk, at| talk.lose(at, talk.conversation));
    }

    /// The server no longer shows the conversation. Its words may go back once it is known to have stopped.
    pub(super) fn follow_ended(&self, subject: Subject, why: &str) {
        if let Subject::Program(program) = subject {
            self.talk.lock().programs.remove(&program);
            return;
        }
        let was_told = std::mem::replace(&mut self.talk.lock().is_hushed, true);
        if was_told {
            return;
        }
        let (agent, why) = (self.this(), why.to_string());
        self.servers
            .attnx
            .host
            .life()
            .go("attnxServerUnread", async move {
                match agent.fence_itself().await {
                    Ok(()) => agent.change(|talk, at| {
                        talk.running = false;
                        talk.say(at, json!({"type": "followEnded", "why": why}).to_string());
                    }),
                    Err(why) => agent.cannot_stop(&why),
                }
            });
    }

    /// Ends the run of a chat on which the server ends each time.
    pub(super) async fn give_up(&self, why: &str) {
        match self.fence_itself().await {
            Ok(()) => self.exited(1, why),
            Err(why) => self.cannot_stop(&why),
        }
    }

    async fn fence_itself(&self) -> Result<(), String> {
        let ctx = self.servers.attnx.host.life().ctx();
        fence(ctx, &self.servers, &self.server, self.conversation()).await
    }

    fn cannot_stop(&self, why: &str) {
        self.change(|talk, _| {
            talk.goes_on_because = Some(why.into());
            talk.down = Some(why.into());
        });
    }

    pub(super) fn exited(&self, code: i64, stderr: &str) {
        self.leave();
        self.change(|talk, at| {
            let stderr = stderr.into();
            talk.push(at, TransportEvent::Exited { code, stderr });
            (talk.is_followed, talk.running) = (false, false);
            talk.sent.clear();
        });
    }

    /// The server does not come back. The chat keeps what it waits for, and goes on when something is asked of it.
    pub(super) fn went_down(&self, why: &str) {
        self.change(|talk, _| talk.down = Some(why.into()));
    }

    fn leave(&self) {
        let left: Vec<_> = {
            let talk = self.talk.lock();
            if !talk.is_followed {
                return;
            }
            let programs = talk.programs.iter().map(|id| Subject::Program(*id));
            programs
                .chain([Subject::Conversation(talk.conversation)])
                .collect()
        };
        if let Some(link) = self.server.state.link() {
            for subject in left {
                link.send(ServerCommand::Leave { subject }.encode());
            }
        }
    }

    fn let_go(&self) {
        self.leave();
        let (conversation, had_all) = {
            let mut talk = self.talk.lock();
            (talk.is_gone, talk.is_followed) = (true, false);
            (talk.conversation, talk.is_caught_up)
        };
        self.server.state.drop_agent(&self.id);
        if had_all {
            self.server.state.is_due(conversation);
            self.servers.settle_soon(&self.server);
        }
        self.servers.look_for_quiet(&self.server);
    }

    /// Has the server run, and says why when it does not.
    fn bring_server(&self) {
        let agent = self.this();
        let life = self.servers.attnx.host.life();
        life.go("attnxServerBring", async move {
            let ctx = agent.servers.attnx.host.life().ctx().clone();
            let brought = agent.servers.ensure(&ctx, &agent.server.profile).await;
            if let Err(err) = brought
                && ctx.err().is_none()
            {
                agent.went_down(&err.to_string());
            }
        });
    }
}

/// The usage of one call of a model, as protocol 1 has it.
fn usage_event(text: &str) -> Option<String> {
    let record: UsageFrame = gojson::read(text.as_bytes())?;
    let usage: Value = serde_json::from_str(record.usage.text()).unwrap_or_default();
    let mut event = json!({
        "event": "modelCalled",
        "provider": record.provider,
        "model": record.model,
        "attempt": record.attempt,
        "end": record.end,
        "milliseconds": record.milliseconds,
        "usage": usage,
        "listCost": record.billing.list_cost,
        "cost": record.billing.cost,
    });
    if !record.billing.payer.is_empty() {
        event["payer"] = record.billing.payer.into();
    }
    Some(json!({"type": "event", "entry": record.id, "event": event}).to_string())
}

struct ServerWatch(Arc<ServerAgent>);

impl LiveWatch for ServerWatch {
    fn woken(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.woken.notified())
    }

    fn lost(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::pending())
    }
}

impl LiveAgent for ServerAgent {
    fn id(&self) -> &str {
        &self.id
    }

    fn credentials(&self) -> Option<u64> {
        Some(self.talk.lock().credentials)
    }

    fn journal(&self) -> String {
        [ON_SERVER, &self.id].join("/")
    }

    fn exists<'a>(&'a self) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(ready(Ok(!self.talk.lock().is_gone)))
    }

    fn has_ended<'a>(&'a self) -> BoxFuture<'a, Result<bool, Error>> {
        let talk = self.talk.lock();
        Box::pin(ready(Ok(talk.has_ended || talk.is_gone)))
    }

    fn watch<'a>(
        &'a self,
        _: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Option<Box<dyn LiveWatch>>, Error>> {
        let was_down = {
            let mut talk = self.talk.lock();
            let was_down = talk.down.take().is_some() && !talk.has_ended;
            talk.is_hushed &= !was_down;
            was_down
        };
        if was_down {
            self.bring_server();
        }
        let watch: Box<dyn LiveWatch> = Box::new(ServerWatch(self.this()));
        Box::pin(ready(Ok(Some(watch))))
    }

    fn read<'a>(&'a self, offset: i64, most: usize) -> BoxFuture<'a, Result<TransportRead, Error>> {
        let mut talk = self.talk.lock();
        while talk.lines.front().is_some_and(|line| line.end <= offset) {
            talk.lines.pop_front();
        }
        let lines: Vec<_> = talk.lines.iter().take(most).cloned().collect();
        let read = match (lines.is_empty(), talk.has_ended, &talk.down) {
            (true, true, _) => Ok(TransportRead::Exited),
            (true, false, Some(why)) => Err(why.clone().into()),
            _ => Ok(TransportRead::Lines {
                lines,
                ack_seq: None,
            }),
        };
        Box::pin(ready(read))
    }

    fn ack(&self, _: u64) {}

    fn write<'a>(
        &'a self,
        _: &'a CancelCtx,
        seq: i64,
        line: &'a str,
    ) -> BoxFuture<'a, Result<Written, Error>> {
        Box::pin(ready(self.take_line(seq, line)))
    }

    fn flush_output<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<Option<i64>, Error>> {
        let end = self.talk.lock().end;
        Box::pin(ready(Ok(Some(end))))
    }

    fn cleanup<'a>(&'a self) -> BoxFuture<'a, Result<(), Error>> {
        self.let_go();
        Box::pin(ready(Ok(())))
    }

    fn pids<'a>(&'a self) -> BoxFuture<'a, Option<(i32, i32)>> {
        Box::pin(ready(None))
    }
}
