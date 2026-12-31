//! What the shared app-server says of a conversation's turns, and what attn asks of one that no terminal needs to show.

use std::sync::Arc;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{
    Compaction, CompactionResult, Conversation, Custody, Input, Kind, Lifetime, Outcome, Reporter,
    SessionFacts, SessionID, Turn, TurnEvent, TurnUse, typed_conversation, user_env,
};
use attn_network::codexshared::{CallError, Client, Message};
use attn_network::json::Raw;
use attn_protocol::Session;
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, files, gojson, pausepoint};
use attn_transcript::transcript::find_archived_codex_transcript;
use futures_util::future::{BoxFuture, ready};
use serde::Serialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::compact::{CompactingCodex, Compactions, ResumedConversation, compact};
use super::harness::CODEX_ID;
use super::shared::{
    CodexShared, Link, Params, SERVER_CALL_LIMIT, SERVER_START_LIMIT, ServerSeen, ask, call,
    grant_approvals, read_thread, set,
};
use super::trust::codex_home;
use crate::server;

pub const CODEX_LINK_KIND: &str = "codex-app-server";
const TURN_STARTING: &str = "codex-turn-starting";
const NOT_SHARED: &str = "this Codex session started before Codex sessions ran on the shared app server, so attn has no way to compact it. Reload the session to move it onto the shared app server, then close it with --compact";

gojson::from_json! {
    #[derive(Clone)]
    pub struct ThreadStatus {
        #[serde(rename = "type")]
        pub kind: String,
        #[serde(rename = "activeFlags")]
        pub active_flags: Vec<String>,
    }

    struct StatusChanged {
        #[serde(rename = "threadId")]
        thread: String,
        status: ThreadStatus,
    }

    struct NameUpdated {
        #[serde(rename = "threadId")]
        thread: String,
        #[serde(rename = "threadName")]
        name: Option<String>,
    }

    pub(super) struct NamedThread {
        #[serde(rename = "threadId")]
        pub thread: String,
    }

    struct Turns {
        data: Vec<ListedTurn>,
    }

    struct ListedTurn {
        id: String,
        status: String,
    }
}

impl ThreadStatus {
    pub fn active(&self) -> bool {
        self.kind == "active"
    }

    pub fn flagged(&self, flag: &str) -> bool {
        self.active_flags.iter().any(|set| set == flag)
    }

    fn turn(&self) -> Option<Turn> {
        match &self.kind[..] {
            "idle" | "notLoaded" => Some(Turn::Ended),
            "active" if self.flagged("waitingOnApproval") => Some(Turn::Approval),
            "active" if self.flagged("waitingOnUserInput") => Some(Turn::Question),
            "active" => Some(Turn::Running),
            _ => None,
        }
    }
}

/// The turn that runs in the conversation, if one does.
pub(super) async fn running_turn(
    ctx: &CancelCtx,
    client: &Client,
    conversation: &str,
) -> Result<Option<String>, CallError> {
    let params = json!({"threadId": conversation, "limit": 1, "sortDirection": "desc"});
    let turns: Turns = ask(ctx, client, "thread/turns/list", &params).await?;
    let latest = turns.data.into_iter().next();
    Ok(latest
        .filter(|turn| turn.status == "inProgress")
        .map(|turn| turn.id))
}

/// A server that answers, and the connection to it.
pub struct Control {
    pub link: Link,
    pub client: Arc<Client>,
}

/// A conversation that attn has open in the server until `unsubscribe`.
pub struct Resumed {
    ctx: CancelCtx,
    client: Arc<Client>,
    conversation: String,
    pub status: ThreadStatus,
}

impl Resumed {
    async fn ask(&self, method: &str, params: &impl Serialize) -> Result<Raw, CallError> {
        call(&self.ctx, &self.client, method, params).await
    }
}

impl ResumedConversation for Resumed {
    fn status(&self) -> &str {
        &self.status.kind
    }

    async fn call(&self, method: &str, params: serde_json::Value) -> Result<(), Error> {
        Ok(self.ask(method, &params).await.map(drop)?)
    }

    async fn unsubscribe(self) {
        let params = json!({"threadId": self.conversation});
        let _ = self.ask("thread/unsubscribe", &params).await;
    }
}

impl CompactingCodex for Arc<CodexShared> {
    type Server = Control;
    type Resumed = Resumed;

    async fn control(&self, ctx: &CancelCtx, profile: &str) -> Result<Control, Error> {
        self.connected(ctx, profile).await
    }

    async fn resume(
        &self,
        ctx: &CancelCtx,
        server: &Control,
        session: &str,
        conversation: &str,
    ) -> Result<Resumed, Error> {
        self.resumed(ctx, &server.client, session, conversation)
            .await
    }

    fn compactions<R>(server: &Control, work: impl FnOnce(&mut Compactions) -> R) -> R {
        work(&mut server.link.state.seen.lock().compacting)
    }
}

struct SharedConversation {
    shared: Arc<CodexShared>,
    facts: SessionFacts,
}

pub fn conversation(shared: &Arc<CodexShared>, facts: SessionFacts) -> Box<dyn Conversation> {
    if facts.lifetime != Some(Lifetime::InServer) {
        return typed_conversation(Some(NOT_SHARED.into()));
    }
    Box::new(SharedConversation {
        shared: shared.clone(),
        facts,
    })
}

impl Conversation for SharedConversation {
    fn deliver<'a>(&'a self, _: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(self.place(input))
    }

    fn compact<'a>(&'a self, _: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(
            async move { compact(&*self.shared.host, &self.shared, &self.facts, &input).await },
        )
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(ready(Ok(())))
    }
}

impl SharedConversation {
    async fn place(&self, input: Input) -> Custody {
        let (shared, facts) = (&self.shared, &self.facts);
        let conversation = &facts.conversation;
        if input.pending_approval || conversation.is_empty() {
            return Custody {
                outcome: Outcome::NotMine,
                ..Custody::default()
            };
        }
        let (ctx, _limit) = CancelCtx::background().with_timeout(SERVER_START_LIMIT);
        let took = async {
            let server = shared.connected(&ctx, &facts.profile).await?;
            let took =
                shared.start_turn(&ctx, &server, facts.session.as_str(), conversation, &input);
            Ok::<_, Error>((took.await?, server))
        };
        let (took_as, server) = match took.await {
            Ok(took) => took,
            Err(err) => {
                return Custody {
                    reason: format!("deliver to shared Codex conversation {conversation}: {err}"),
                    ..Custody::default()
                };
            }
        };
        if !facts.session.is_empty() {
            let (host, facts) = (shared.host.clone(), facts.clone());
            server.link.state.events.run(&*shared.host, async move {
                let sessions = host.sessions();
                sessions
                    .ensure_transcript_watcher(facts.session.as_str(), &facts.path)
                    .await;
            });
        }
        Custody {
            outcome: Outcome::Taken,
            at: Some(shared.host.clock().wall()),
            took_as,
            ..Custody::default()
        }
    }
}

impl ServerSeen {
    /// Ends once the conversation runs no turn.
    fn await_idle(&mut self, conversation: &str) -> Arc<CancellationToken> {
        let waits = &mut self.idle_waits;
        waits.entry(conversation.into()).or_default().clone()
    }

    fn forget_idle_wait(&mut self, conversation: &str, idle: &Arc<CancellationToken>) {
        let waiting = self.idle_waits.get(conversation);
        if waiting.is_some_and(|waiting| Arc::ptr_eq(waiting, idle)) {
            self.idle_waits.remove(conversation);
        }
    }
}

async fn await_ended(
    ctx: &CancelCtx,
    ended: &CancellationToken,
    limit: Duration,
) -> Result<(), CallError> {
    let (ctx, _limit) = ctx.with_timeout(limit);
    Ok(ctx.wait(ended.cancelled()).await?)
}

impl CodexShared {
    pub async fn launched_shared(&self, session: &str) -> bool {
        let launched = self.host.sessions().lifetime(session).await;
        launched.is_some_and(|(agent, kind, lifetime)| {
            lifetime == Lifetime::InServer && agent == CODEX_ID && kind == Kind::Terminal
        })
    }

    /// Empty for a session that does not run on the shared server.
    pub async fn conversation(&self, session: &str) -> String {
        match self.launched_shared(session).await {
            true => self.host.sessions().conversation(session).await,
            false => String::new(),
        }
    }

    /// The session that holds the conversation, or empty.
    pub async fn holder(&self, profile: &str, conversation: &str) -> SessionID {
        let session = self.host.sessions().holder(profile, conversation).await;
        if session.is_empty() || !self.launched_shared(session.as_str()).await {
            return SessionID::default();
        }
        session
    }

    pub(super) async fn connected(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
    ) -> Result<Control, Error> {
        let link = self.ensure_server(ctx, profile, "").await?;
        match link.state.client() {
            Some(client) => Ok(Control { link, client }),
            None => Err(format!(
                "the shared Codex app-server of profile {profile} dropped its connection"
            )
            .into()),
        }
    }

    async fn start_turn(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &Control,
        session: &str,
        conversation: &str,
        input: &Input,
    ) -> Result<TurnUse, Error> {
        pausepoint::at(TURN_STARTING).await;
        let resumed = self
            .resumed(ctx, &server.client, session, conversation)
            .await?;
        let took = self.place_turn(ctx, server, &resumed, input).await;
        resumed.unsubscribe().await;
        took
    }

    async fn place_turn(
        &self,
        ctx: &CancelCtx,
        server: &Control,
        resumed: &Resumed,
        input: &Input,
    ) -> Result<TurnUse, Error> {
        let conversation = &resumed.conversation;
        let mut params = json!({
            "threadId": conversation,
            "input": [{"type": "text", "text": input.text, "text_elements": []}],
        });
        let mut took = TurnUse::Queue;
        let running = match resumed.status.active() {
            true => running_turn(ctx, &server.client, conversation).await?,
            false => None,
        };
        if let Some(running) = running.filter(|turn| !turn.is_empty()) {
            if input.turn != TurnUse::Interrupt {
                params["expectedTurnId"] = running.into();
                resumed.ask("turn/steer", &params).await?;
                return Ok(TurnUse::Steer);
            }
            let interrupted = self.interrupt(ctx, server, resumed, &running).await;
            interrupted.map_err(|err| format!("interrupt turn {running}: {err}"))?;
            took = TurnUse::Interrupt;
        }
        let profile = &server.link.profile;
        self.restore_map(ctx, Some(&server.client), profile, conversation)
            .await;
        resumed.ask("turn/start", &params).await?;
        Ok(took)
    }

    async fn interrupt(
        &self,
        ctx: &CancelCtx,
        server: &Control,
        resumed: &Resumed,
        turn: &str,
    ) -> Result<(), CallError> {
        let (seen, conversation) = (&server.link.state.seen, &resumed.conversation);
        let idle = seen.lock().await_idle(conversation);
        self.interrupting(turn);
        let params = json!({"threadId": conversation, "turnId": turn});
        let ended = async {
            resumed.ask("turn/interrupt", &params).await?;
            await_ended(ctx, &idle, SERVER_CALL_LIMIT).await
        };
        let ended = ended.await;
        if ended.is_err() {
            seen.lock().forget_idle_wait(conversation, &idle);
            self.took_own_interrupt(turn);
        }
        ended
    }

    pub(super) async fn resumed(
        &self,
        ctx: &CancelCtx,
        client: &Arc<Client>,
        session: &str,
        conversation: &str,
    ) -> Result<Resumed, Error> {
        let sessions = self.host.sessions();
        let info = sessions.launch_info(session, CODEX_ID).await;
        let mut config = Params::new();
        let mut resume = Params::new();
        set(&mut resume, "threadId", conversation);
        set(&mut resume, "excludeTurns", &true);
        if let Some(shown) = sessions.get(session).await {
            let (profile, dir) = (&shown.profile_id, shown.directory.as_unverified_str());
            let cap = info.context_cap;
            let tools = self
                .load_config(ctx, &mut config, cap, profile.as_str(), dir)
                .await?;
            self.instruct(ctx, &mut resume, session, &tools, profile.as_str(), dir)
                .await?;
        }
        set(&mut resume, "config", &config);
        grant_approvals(&mut resume, info.approval_route);
        let resumed = call(ctx, client, "thread/resume", &resume).await?;
        let subscribed = Resumed {
            ctx: ctx.clone(),
            client: client.clone(),
            conversation: conversation.into(),
            status: ThreadStatus::default(),
        };
        let status = resumed
            .read_object::<super::shared::ThreadRead>()?
            .thread
            .status;
        Ok(Resumed {
            status,
            ..subscribed
        })
    }

    pub(super) async fn observe(self: &Arc<Self>, session: &str, turn: Turn) {
        let sessions = self.host.sessions();
        let Some(shown) = sessions.get(session).await else {
            return;
        };
        if sessions.hidden(session).await || self.follows_server(session) {
            return self.report(session, &shown, turn).await;
        }
        sessions.trace_server_status(session, turn, self.host.clock().wall());
        if turn == Turn::Ended && self.terminal_claims_working(session) {
            self.check_working_soon(session).await;
        }
    }

    pub(super) async fn report(&self, session: &str, shown: &Session, turn: Turn) {
        let (sessions, events) = (self.host.sessions(), self.host.events());
        let now = self.host.clock().wall();
        sessions.trace_server_status(session, turn, now);
        let reporter = Reporter::Session(SessionID::new(session));
        if turn == Turn::Ended {
            let evidence = sessions.evidence(session).unwrap_or_default();
            let open = evidence.turn_open || evidence.tool_open;
            if !open && !in_turn(&shown.state) {
                return;
            }
            if open {
                let aborted = TurnEvent {
                    turn: Turn::Aborted,
                    inferred: true,
                    detail: "the shared Codex app-server ended the turn".into(),
                    ..TurnEvent::default()
                };
                events.turn(&reporter, now, aborted).await;
            }
        }
        let reported = TurnEvent {
            turn,
            inferred: true,
            status: true,
            ..TurnEvent::default()
        };
        events.turn(&reporter, now, reported).await;
    }

    pub(super) fn observe_status(
        self: &Arc<Self>,
        link: &Link,
        seen: &mut ServerSeen,
        message: &Message,
    ) {
        let Ok(StatusChanged { thread, status }) = message.params.read_object() else {
            return;
        };
        if thread.is_empty() {
            return;
        }
        let idle = match status.active() {
            true => None,
            false => seen.idle_waits.remove(&thread),
        };
        let own_interrupt_ended = idle.is_some();
        if let Some(idle) = idle {
            idle.cancel();
        }
        if let Some(ended) = seen.compacting.step(&thread, &status.kind) {
            let host = self.host.clone();
            link.state.events.run(&*self.host, async move {
                let compacted = Compaction {
                    input: ended.delivery,
                    result: CompactionResult::Compacted,
                    ..Compaction::default()
                };
                host.events()
                    .compaction(ended.session.as_str(), compacted)
                    .await;
            });
        }
        let Some(turn) = status.turn() else {
            return;
        };
        let (shared, profile) = (self.clone(), link.profile.clone());
        link.state.events.run(&*self.host, async move {
            let holder = shared.holder(&profile, &thread).await;
            if !own_interrupt_ended {
                shared.observe(holder.as_str(), turn).await;
            }
            if turn == Turn::Ended {
                let ready = Compaction {
                    result: CompactionResult::Ready,
                    ..Compaction::default()
                };
                shared
                    .host
                    .events()
                    .compaction(holder.as_str(), ready)
                    .await;
            }
        });
    }

    async fn hidden_sessions(&self, profile: &str) -> Vec<SessionID> {
        let sessions = self.host.sessions();
        let mut hidden = Vec::new();
        for session in sessions.list().await {
            if session.profile_id.as_str() == profile
                && self.launched_shared(session.id.as_str()).await
                && sessions.hidden(session.id.as_str()).await
            {
                hidden.push(session.id);
            }
        }
        hidden
    }

    pub(super) async fn read_hidden(self: &Arc<Self>, link: &Link, client: &Client) {
        for session in self.hidden_sessions(&link.profile).await {
            let conversation = self.conversation(session.as_str()).await;
            match read_thread(self.host.life().ctx(), client, &conversation).await {
                Ok(thread) => {
                    if let Some(turn) = thread.status.turn() {
                        self.observe(session.as_str(), turn).await;
                    }
                }
                Err(err) => self.logf(&format!(
                    "reading the turn of hidden session {session}: {err}"
                )),
            }
        }
    }

    pub(super) async fn server_gone(self: &Arc<Self>, profile: &str) {
        let hidden = self.hidden_sessions(profile).await;
        if hidden.is_empty() {
            return;
        }
        let shared = self.clone();
        let link = self.server(profile);
        link.state.events.run(&*self.host, async move {
            for session in hidden {
                shared.observe(session.as_str(), Turn::Ended).await;
            }
        });
    }

    async fn archive_conversation(self: &Arc<Self>, profile: &str, closed: &str, id: &str) {
        let background = CancelCtx::background();
        let archived = async {
            let (ctx, _limit) = background.with_timeout(SERVER_START_LIMIT);
            let server = self.connected(&ctx, profile).await?;
            let params = json!({"threadId": id});
            let archived = call(&background, &server.client, "thread/archive", &params);
            Ok::<_, Error>(archived.await.map(drop)?)
        };
        if let Err(err) = archived.await {
            self.logf(&format!(
                "conversation {id} of closed session {closed} stays unarchived: {err}"
            ));
        }
    }

    pub async fn session_closed(self: &Arc<Self>, session: &str, profile: &str, released: &str) {
        let _lease = server::acquire_lease(self, profile).await;
        if !released.is_empty() {
            self.archive_conversation(profile, session, released).await;
        }
    }

    /// Takes the conversation out of Codex's archive, if it is there.
    pub async fn restore(self: &Arc<Self>, profile: &str, conversation: &str) -> Result<(), Error> {
        let (env, id) = (user_env(&*self.host).await, conversation.to_string());
        let archived =
            files::outside(move |fs| find_archived_codex_transcript(fs, &codex_home(&env), &id));
        if archived.await.is_empty() {
            return Ok(());
        }
        let _lease = server::acquire_lease(self, profile).await;
        let background = CancelCtx::background();
        let (ctx, _limit) = background.with_timeout(SERVER_START_LIMIT);
        let server = self.connected(&ctx, profile).await?;
        let params = json!({"threadId": conversation});
        let restored = call(&background, &server.client, "thread/unarchive", &params).await;
        restored
            .map(drop)
            .map_err(|err| format!("unarchive Codex conversation {conversation}: {err}").into())
    }

    pub(super) async fn unarchive_for_resume(self: &Arc<Self>, profile: &str, message: &Message) {
        let Ok(NamedThread { thread }) = message.params.read_object() else {
            return;
        };
        if let Err(err) = self.restore(profile, &thread).await {
            self.logf(&format!("conversation {thread} stays archived: {err}"));
        }
    }

    pub(super) fn observe_name(self: &Arc<Self>, link: &Link, message: &Message) {
        let Ok(NameUpdated { thread, name }) = message.params.read_object() else {
            return;
        };
        let Some(name) = name.filter(|_| !thread.is_empty()) else {
            return;
        };
        let (shared, profile) = (self.clone(), link.profile.clone());
        link.state.events.run(&*self.host, async move {
            let session = shared.holder(&profile, &thread).await;
            let name = name.trim();
            if shared.host.sessions().get(session.as_str()).await.is_some() && !name.is_empty() {
                shared.host.events().named(session.as_str(), name).await;
            }
        });
    }

    pub async fn renamed(self: &Arc<Self>, session: &str, label: &str) {
        let conversation = self.conversation(session).await;
        let shown = self.host.sessions().get(session).await;
        let Some(shown) = shown.filter(|_| !conversation.is_empty()) else {
            return;
        };
        let Some(link) = self.servers.get(shown.profile_id.as_str()) else {
            return;
        };
        let (shared, renamed, label) = (self.clone(), link.clone(), label.to_string());
        link.state.events.run(&*self.host, async move {
            let Some(client) = renamed.state.client() else {
                return;
            };
            let params = json!({"threadId": conversation, "name": label});
            let life = shared.host.life().ctx();
            if let Err(err) = call(life, &client, "thread/name/set", &params).await {
                let label = quote(&label);
                shared.logf(&format!(
                    "naming conversation {conversation} {label}: {err}"
                ));
            }
        });
    }

    /// Whether a terminal shows Codex in the profile, or a session of the profile runs on its server.
    pub(super) async fn needed(&self, profile: &str) -> bool {
        let shown = |known: &super::shared::Known| {
            let mut views = known.views.values();
            views.any(|view| view.profile == profile)
        };
        if shown(&self.known.lock()) {
            return true;
        }
        for session in self.host.sessions().list().await {
            if session.profile_id.as_str() == profile
                && session.agent == CODEX_ID
                && self.launched_shared(session.id.as_str()).await
            {
                return true;
            }
        }
        false
    }

    /// The other profile whose server has loaded the conversation.
    pub(super) fn loaded_elsewhere(&self, profile: &str, conversation: &str) -> Option<String> {
        let mut others = self.servers.all().into_iter();
        let holds = |link: &Link| {
            link.profile != profile && link.state.seen.lock().held.contains_key(conversation)
        };
        others.find(holds).map(|link| link.profile.clone())
    }

    /// Empty when the profile's server does not run.
    pub fn running_socket(&self, profile: &str) -> String {
        let link = self.servers.get(profile);
        let running = link.filter(|link| link.state.client().is_some());
        running.map_or_else(String::new, |link| link.state.socket.clone())
    }
}

fn in_turn(state: &attn_protocol::SessionState) -> bool {
    matches!(
        state,
        attn_protocol::SessionState::Working
            | attn_protocol::SessionState::PendingApproval
            | attn_protocol::SessionState::Unknown
    )
}
