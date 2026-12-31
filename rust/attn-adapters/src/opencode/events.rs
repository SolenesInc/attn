use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{
    Compaction, CompactionResult, Kind, Prompt, Reporter, SessionID, ToolUse, Turn, TurnEvent,
};
use attn_protocol::Session;
use attn_rt::CancelCtx;
use attn_rt::gojson::{self, from_json};
use attn_rt::golang::filepath::{is_abs, join};
use attn_rt::golang::tolerant_text;
use attn_transcript::sessioncost::{Observation, Usage};
use futures_util::future::BoxFuture;

use super::api::{Endpoint, Form, Permission, RunError, ServerEvent, ServerMessage, why_failed};
use super::caller::{parent_of, too_deep};
use super::conversation::{PendingCompaction, message_id};
use super::harness::{ID, Runtime, instructions_id, profile_label};
use super::server::{CALL_LIMIT, ProfileServer, died, serves_generation};
use super::view::MAX_PARENTS;
use super::{Known, is};

/// How long the follower waits before it connects again to a server that still runs.
const FOLLOW_RETRY: Duration = Duration::from_millis(250);
const FOLLOW_RETRY_TIMER: &str = "opencode-follow-retry";
const USAGE_SOURCE: &str = "opencode:";
const SERVER_STOPPED: &str =
    "OpenCode's server stopped during the turn; nothing it was doing was run again";

/// Follows the events of one server from its start to its end, and tells the daemon of the turns in it.
pub(super) struct Follower {
    pub r: Arc<Runtime>,
    pub server: ProfileServer,
    pub at: Endpoint,
    pub generation: u64,
    /// By conversation, empty for one that nothing started.
    pub parents: HashMap<String, String>,
    pub turns: BTreeMap<String, RunningTurn>,
    /// The prompts that wait, by their id in the inbox.
    pub queued: HashMap<String, Queued>,
    /// The calls of tools that edit files, by id.
    pub calls: HashMap<String, Call>,
}

#[derive(Debug, Default)]
pub(super) struct RunningTurn {
    pub running: bool,
    pub said: String,
    /// What waits for an approval, by the id of the question.
    pub asks: BTreeMap<String, String>,
    pub forms: HashSet<String>,
}

#[derive(Debug, Default)]
pub(super) struct Queued {
    pub root: String,
    pub conversation: String,
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub(super) struct Call {
    pub root: String,
    pub conversation: String,
    pub path: String,
}

from_json! {
    struct EventData {
        #[serde(rename = "sessionID")]
        session: String,
        #[serde(rename = "parentID")]
        parent: String,
        text: String,
        title: String,
        error: Option<RunError>,
        reason: String,
        id: String,
        #[serde(rename = "requestID")]
        request: String,
        name: String,
        #[serde(rename = "inboxID")]
        inbox: String,
        item: Item,
        form: Form, |
        input,
    }

    struct Item {
        #[serde(rename = "type")]
        kind: String,
        payload: Payload,
    }

    struct Payload {
        text: String,
    }

    struct EditInput {
        path: String,
    }
}

pub(super) fn in_turn(state: &attn_protocol::SessionState) -> bool {
    matches!(
        state,
        attn_protocol::SessionState::Working
            | attn_protocol::SessionState::PendingApproval
            | attn_protocol::SessionState::Unknown
    )
}

/// The report of a turn that ended with its server.
pub(super) fn cut_short() -> TurnEvent {
    TurnEvent {
        turn: Turn::Aborted,
        inferred: true,
        detail: SERVER_STOPPED.into(),
        ..TurnEvent::default()
    }
}

fn status(turn: Turn, said: Option<String>, inferred: bool) -> TurnEvent {
    TurnEvent {
        turn,
        status: true,
        inferred,
        said,
        ..TurnEvent::default()
    }
}

fn stopped(turn: Turn, inferred: bool, detail: impl Into<String>) -> TurnEvent {
    TurnEvent {
        turn,
        inferred,
        detail: detail.into(),
        ..TurnEvent::default()
    }
}

/// The holder of the conversation, or else the session that asked for the compaction.
fn asker(holder: SessionID, pending: &PendingCompaction) -> SessionID {
    match holder.is_empty() {
        true => pending.session.clone(),
        false => holder,
    }
}

impl Runtime {
    pub async fn follow(
        self: Arc<Self>,
        ctx: CancelCtx,
        server: ProfileServer,
        at: Endpoint,
        generation: u64,
    ) {
        let host = self.host.clone();
        let life = host.life();
        let mut follower = Follower::new(self, server, at, generation);
        loop {
            let ended = follower.stream(&ctx).await;
            if life.ended() {
                return;
            }
            if let Some(cause) = ctx.err() {
                if cause == died() {
                    follower.server_gone().await;
                }
                return;
            }
            if !serves_generation(&follower.server, generation, &follower.at) {
                return follower.server_gone().await;
            }
            follower.logf(|profile| {
                format!("the event stream of profile {profile}'s server ended ({ended}); connecting again")
            });
            let mut retry = host.clock().new_timer(FOLLOW_RETRY_TIMER, FOLLOW_RETRY);
            if let Err(cause) = ctx.wait(retry.fired()).await {
                if !life.ended() && cause == died() {
                    follower.server_gone().await;
                }
                return;
            }
        }
    }
}

impl Follower {
    pub fn new(r: Arc<Runtime>, server: ProfileServer, at: Endpoint, generation: u64) -> Follower {
        Follower {
            r,
            server,
            at,
            generation,
            parents: HashMap::new(),
            turns: BTreeMap::new(),
            queued: HashMap::new(),
            calls: HashMap::new(),
        }
    }

    fn logf(&self, line: impl FnOnce(&str) -> String) {
        self.r.logf(&line(profile_label(&self.server.profile)));
    }

    /// Reads events until there are no more, and gives why.
    async fn stream(&mut self, ctx: &CancelCtx) -> Error {
        let mut lines = match self.at.events(ctx).await {
            Ok(lines) => lines,
            Err(err) => return err,
        };
        loop {
            let line = match lines.next(ctx).await {
                Ok(line) => line,
                Err(Some(err)) => return err,
                Err(None) => return "the server closed the stream".into(),
            };
            let Some(data) = line.strip_prefix(b"data:") else {
                continue;
            };
            match gojson::parse(tolerant_text(data).trim().as_bytes()) {
                Ok(event) => self.handle(ctx, event).await,
                Err(err) => self.logf(|profile| {
                    format!("an event of profile {profile}'s server does not parse: {err}")
                }),
            }
        }
    }

    fn is_current(&self) -> bool {
        self.server.is_generation(self.generation)
    }

    pub async fn handle(&mut self, ctx: &CancelCtx, event: ServerEvent) {
        if ctx.err().is_some() || !self.is_current() {
            return;
        }
        match &event.kind[..] {
            "server.connected" => return self.reconcile(ctx).await,
            "model.updated" => {
                let (host, profile) = (&self.r.host, &self.server.profile);
                return host
                    .invalidate_models(ID, Some(Kind::Terminal), profile)
                    .await;
            }
            _ => {}
        }
        let mut data: EventData = match gojson::parse(event.data.text().as_bytes()) {
            Ok(data) => data,
            Err(err) => {
                let kind = &event.kind;
                return self.logf(|profile| {
                    format!("event {kind} of profile {profile}'s server does not parse: {err}")
                });
            }
        };
        if event.kind == "form.created" {
            let form = std::mem::take(&mut data.form);
            (data.session, data.id, data.title) = (form.session, form.id, form.title);
        }
        if data.session.is_empty() {
            return;
        }
        match &event.kind[..] {
            "session.created" => {
                self.parents.insert(data.session, data.parent);
            }
            "session.deleted" => self.session_deleted(&data.session).await,
            _ => {
                if let Some(root) = self.root(ctx, &data.session).await {
                    self.apply(ctx, &event, data, &root).await;
                }
            }
        }
    }

    /// Applies an event to the turn of the conversation that the user sees.
    async fn apply(&mut self, ctx: &CancelCtx, event: &ServerEvent, data: EventData, root: &str) {
        let is_root = root == data.session;
        let kind = &event.kind[..];
        match kind {
            "session.execution.started" if is_root => {
                let turn = self.turn(root);
                (turn.running, turn.said) = (true, String::new());
                self.report(root, status(Turn::Running, None, false)).await;
            }
            "session.execution.succeeded" => {
                self.usage(ctx, root, &data.session).await;
                if is_root {
                    self.ended(root, true).await;
                }
            }
            "session.execution.failed" => {
                self.usage(ctx, root, &data.session).await;
                if is_root {
                    let why = why_failed(data.error.as_ref());
                    self.report(root, stopped(Turn::Failed, false, why)).await;
                    self.ended(root, false).await;
                }
            }
            "session.execution.interrupted" => {
                self.usage(ctx, root, &data.session).await;
                if is_root {
                    let why = format!("OpenCode stopped the turn ({})", data.reason);
                    self.report(root, stopped(Turn::Aborted, false, why)).await;
                    self.ended(root, false).await;
                }
            }
            "session.text.ended" if is_root => self.turn(root).said = data.text,
            "permission.asked" => self.asked(ctx, event, root).await,
            "permission.replied" => {
                let turn = self.turns.get_mut(root);
                let answered = |turn: &mut RunningTurn| {
                    turn.asks.remove(&data.request).is_some() && turn.running
                };
                if turn.is_some_and(answered) {
                    self.waiting(root).await;
                }
            }
            "form.created" if !data.id.is_empty() => {
                self.turn(root).forms.insert(data.id);
                self.waiting(root).await;
            }
            "form.replied" | "form.cancelled" => {
                let turn = self.turns.get_mut(root);
                if turn.is_some_and(|turn| turn.forms.remove(&data.id) && turn.running) {
                    self.waiting(root).await;
                }
            }
            "session.renamed" => {
                let (holder, title) = (self.holder(root).await, data.title.trim());
                if is_root && !holder.is_empty() && !title.is_empty() {
                    self.r.host.events().named(holder.as_str(), title).await;
                }
            }
            "session.inbox.enqueued" => {
                let queued = Queued {
                    root: root.into(),
                    conversation: data.session,
                    kind: data.item.kind,
                    text: data.item.payload.text,
                };
                self.queued.insert(data.inbox, queued);
            }
            "session.inbox.cancelled" => {
                self.queued.remove(&data.inbox);
            }
            "session.inbox.delivered" => {
                let queued = self.queued.remove(&data.inbox);
                let holder = self.holder(root).await;
                if let Some(queued) = queued
                    && is_root
                    && queued.kind == "user"
                    && !holder.is_empty()
                {
                    let prompt = Prompt {
                        text: queued.text,
                        live: true,
                        ..Prompt::default()
                    };
                    let (host, from) = (&self.r.host, Reporter::Session(holder));
                    let now = host.clock().wall();
                    host.events().prompt(&from, now, prompt).await;
                }
            }
            "session.compaction.started" => {
                let holder = self.holder(root).await;
                if is_root && !holder.is_empty() {
                    self.compacting(holder, true, &data.reason).await;
                }
            }
            "session.compaction.ended" if is_root => {
                self.compacted(root, &data.reason, None).await;
            }
            "session.compaction.failed" if is_root => {
                let why = why_failed(data.error.as_ref());
                self.compacted(root, &data.reason, Some(why)).await;
            }
            "session.tool.input.started" if edits(&data.name) => {
                let call = Call {
                    root: root.into(),
                    conversation: data.session,
                    path: String::new(),
                };
                self.calls.insert(data.id, call);
            }
            "session.tool.called" => {
                if !self.calls.contains_key(&data.id) && !edits(&data.name) {
                    return;
                }
                match gojson::parse::<EditInput>(data.input.text().as_bytes()) {
                    Ok(input) if !input.path.is_empty() => {
                        let call = Call {
                            root: root.into(),
                            conversation: data.session,
                            path: input.path,
                        };
                        self.calls.insert(data.id, call);
                    }
                    Ok(_) => {}
                    Err(err) => {
                        let id = &data.id;
                        self.logf(|profile| format!("tool call {id} input of profile {profile}'s server does not parse: {err}"));
                    }
                }
            }
            "session.tool.failed" => {
                self.calls.remove(&data.id);
            }
            "session.tool.success" => {
                let call = self.calls.remove(&data.id).unwrap_or_default();
                if !call.path.is_empty() {
                    self.edited(root, call.path).await;
                }
            }
            _ => {}
        }
    }

    async fn asked(&mut self, ctx: &CancelCtx, event: &ServerEvent, root: &str) {
        let asked: Permission = match gojson::parse(event.data.text().as_bytes()) {
            Ok(asked) => asked,
            Err(err) => {
                return self.logf(|profile| {
                    format!("permission event of profile {profile}'s server does not parse: {err}")
                });
            }
        };
        if asked.id.is_empty() || self.approve(ctx, root, &asked).await {
            return;
        }
        let detail = asked.detail();
        self.turn(root).asks.insert(asked.id, detail);
        self.waiting(root).await;
    }

    async fn compacting(&self, session: SessionID, active: bool, trigger: &str) {
        let events = self.r.host.events();
        events
            .compacting(&Reporter::Session(session), active, trigger)
            .await;
    }

    /// The server ended a compaction, with why when it failed.
    async fn compacted(&self, root: &str, reason: &str, failed: Option<String>) {
        let holder = self.holder(root).await;
        if !holder.is_empty() {
            self.compacting(holder.clone(), false, reason).await;
        }
        let Some(pending) = self.r.compacted(root) else {
            return;
        };
        let target = asker(holder, &pending);
        if target.is_empty() {
            return;
        }
        let compaction = Compaction {
            input: pending.input,
            result: match failed {
                Some(_) => CompactionResult::Failed,
                None => CompactionResult::Compacted,
            },
            reason: failed.unwrap_or_default(),
            ..Compaction::default()
        };
        self.r
            .host
            .events()
            .compaction(target.as_str(), compaction)
            .await;
    }

    /// Tells who asked for a compaction that its end will not be told.
    async fn lost_compaction(&self, root: &str, pending: PendingCompaction, reason: &str) {
        let target = asker(self.holder(root).await, &pending);
        if target.is_empty() {
            return;
        }
        self.compacting(target.clone(), false, "").await;
        let compaction = Compaction {
            input: pending.input,
            result: CompactionResult::Failed,
            reason: reason.into(),
            ..Compaction::default()
        };
        self.r
            .host
            .events()
            .compaction(target.as_str(), compaction)
            .await;
    }

    async fn session_deleted(&mut self, id: &str) {
        let mut deleted = HashSet::from([id.to_string()]);
        loop {
            let children = self
                .parents
                .iter()
                .filter(|(child, parent)| deleted.contains(*parent) && !deleted.contains(*child));
            let children: Vec<String> = children.map(|(child, _)| child.clone()).collect();
            if children.is_empty() {
                break;
            }
            deleted.extend(children);
        }
        for id in &deleted {
            self.turns.remove(id);
            self.parents.remove(id);
            if let Some(pending) = self.r.compacted(id) {
                let reason = "the OpenCode conversation was deleted during compaction";
                self.lost_compaction(id, pending, reason).await;
            }
        }
        let gone = |root: &str, conversation: &str| {
            deleted.contains(root) || deleted.contains(conversation)
        };
        self.calls
            .retain(|_, call| !gone(&call.root, &call.conversation));
        self.queued
            .retain(|_, item| !gone(&item.root, &item.conversation));
    }

    pub fn turn(&mut self, root: &str) -> &mut RunningTurn {
        self.turns.entry(root.into()).or_default()
    }

    /// The conversation that the user sees, of which this one is a part.
    async fn root(&mut self, ctx: &CancelCtx, id: &str) -> Option<String> {
        match self.root_of(ctx, id).await {
            Ok(root) => Some(root),
            Err(err) => {
                self.logf(|profile| format!("read conversation {id} of profile {profile}: {err}"));
                None
            }
        }
    }

    async fn root_of(&mut self, ctx: &CancelCtx, id: &str) -> Result<String, Error> {
        let mut id = id.to_string();
        for _ in 0..=MAX_PARENTS {
            let parent = match self.parents.get(&id) {
                Some(parent) => parent.clone(),
                None => {
                    let parent = parent_of(ctx, &self.at, &id).await?;
                    self.parents.insert(id.clone(), parent.clone());
                    parent
                }
            };
            if parent.is_empty() {
                return Ok(id);
            }
            id = parent;
        }
        Err(too_deep(&id))
    }

    /// Allows what the server asks of a session that asks nothing of its user, and says whether it did.
    async fn approve(&self, ctx: &CancelCtx, root: &str, asked: &Permission) -> bool {
        let holder = self.holder(root).await;
        if holder.is_empty() || asked.metadata.required {
            return false;
        }
        let sessions = self.r.host.sessions();
        if !sessions.launch_info(holder.as_str(), ID).await.unprompted {
            return false;
        }
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        match self.at.allow_once(&ctx, asked).await {
            Err(err) if !is(&err, Known::NotFound) => {
                let detail = asked.detail();
                self.r
                    .logf(&format!("approve {detail} for session {holder}: {err}"));
                false
            }
            _ => true,
        }
    }

    /// The open questions of the conversation and of those it started.
    fn pending<'a>(
        &'a mut self,
        ctx: &'a CancelCtx,
        conversation: &'a str,
        depth: usize,
        seen: &'a mut HashSet<String>,
    ) -> BoxFuture<'a, Result<(Vec<Permission>, Vec<Form>), Error>> {
        Box::pin(async move {
            if depth > MAX_PARENTS || !seen.insert(conversation.into()) {
                return Ok(Default::default());
            }
            let mut asks = self.at.permissions(ctx, conversation).await?;
            let mut forms = self.at.forms(ctx, conversation).await?;
            if depth == MAX_PARENTS {
                return Ok((asks, forms));
            }
            for child in self.at.sessions(ctx, "parentID", conversation).await? {
                if seen.contains(&child.id) {
                    continue;
                }
                self.parents.insert(child.id.clone(), conversation.into());
                match self.pending(ctx, &child.id, depth + 1, seen).await {
                    Ok((its_asks, its_forms)) => {
                        asks.extend(its_asks);
                        forms.extend(its_forms);
                    }
                    Err(err) if is(&err, Known::NotFound) => {}
                    Err(err) => return Err(err),
                }
            }
            Ok((asks, forms))
        })
    }

    /// The session that holds the conversation open, or empty.
    async fn holder(&self, root: &str) -> SessionID {
        let sessions = self.r.host.sessions();
        let holder = sessions.holder(&self.server.profile, root).await;
        match !holder.is_empty() && self.r.launched(holder.as_str()).await {
            true => holder,
            false => SessionID::default(),
        }
    }

    async fn report(&self, root: &str, event: TurnEvent) {
        let holder = self.holder(root).await;
        if !holder.is_empty() {
            let (host, from) = (&self.r.host, Reporter::Session(holder));
            let now = host.clock().wall();
            host.events().turn(&from, now, event).await;
        }
    }

    async fn ended(&mut self, root: &str, answered: bool) {
        let turn = self.turn(root);
        let said = std::mem::take(&mut turn.said);
        turn.running = false;
        turn.asks.clear();
        turn.forms.clear();
        self.drop_calls_for(root);
        let holder = self.holder(root).await;
        let said = answered.then_some(said);
        self.report(root, status(Turn::Ended, said, false)).await;
        if holder.is_empty() {
            return;
        }
        if answered {
            self.r.host.events().replied(holder.as_str()).await;
        }
        self.ready_to_compact(holder.as_str()).await;
    }

    async fn ready_to_compact(&self, holder: &str) {
        let ready = Compaction {
            result: CompactionResult::Ready,
            ..Compaction::default()
        };
        self.r.host.events().compaction(holder, ready).await;
    }

    fn drop_calls_for(&mut self, root: &str) {
        self.calls.retain(|_, call| call.root != root);
    }

    /// Reports what the turn waits for, or that it goes on.
    async fn waiting(&mut self, root: &str) {
        let turn = self.turn(root);
        turn.running = true;
        let event = match turn.asks.values().next() {
            Some(detail) => stopped(Turn::Approval, false, detail.clone()),
            None if !turn.forms.is_empty() => status(Turn::Question, None, false),
            None => status(Turn::Running, None, false),
        };
        self.report(root, event).await;
    }

    async fn usage(&self, ctx: &CancelCtx, root: &str, conversation: &str) {
        let holder = self.holder(root).await;
        if holder.is_empty() {
            return;
        }
        let info = {
            let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
            self.at.session(&ctx, conversation).await
        };
        let info = match info {
            Ok(info) => info,
            Err(err) => {
                let line = format!("read what conversation {conversation} spent: {err}");
                return self.r.logf(&line);
            }
        };
        let Some(model) = info.model else { return };
        let tokens = info.tokens;
        let spent = Observation {
            observation_id: conversation.into(),
            model: format!("{}/{}", model.provider, model.id),
            usage: Usage {
                input_tokens: tokens.input,
                output_tokens: tokens.output.wrapping_add(tokens.reasoning),
                cache_read_input_tokens: tokens.cache.read,
                unclassified_cache_write_tokens: tokens.cache.write,
                reported_cost_usd: info.cost,
                ..Usage::default()
            },
            ..Observation::default()
        };
        let source = format!("{USAGE_SOURCE}{conversation}");
        let events = self.r.host.events();
        events
            .usage(holder.as_str(), &source, conversation == root, vec![spent])
            .await;
    }

    async fn edited(&self, root: &str, mut path: String) {
        let holder = self.holder(root).await;
        if holder.is_empty() {
            return;
        }
        let host = &self.r.host;
        if let Some(session) = host.sessions().get(holder.as_str()).await
            && !is_abs(&path)
        {
            path = join(&[session.directory.as_unverified_str(), &path]);
        }
        let used = ToolUse {
            edited_files: vec![path.clone()],
            ..ToolUse::default()
        };
        if let Err(err) = host.events().tool(holder.as_str(), used).await {
            self.r
                .logf(&format!("session {holder} edited {path}: {err}"));
        }
    }

    /// Brings what the daemon knows of the turns to what the server says now, after a time that no event tells of.
    pub async fn reconcile(&mut self, ctx: &CancelCtx) {
        let compacts = self.r.profile_compacts(&self.server.profile);
        let running = {
            let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
            self.at.active(&ctx).await
        };
        let running = match running {
            Ok(running) => running,
            Err(err) => {
                return self.logf(|profile| {
                    format!("read the running turns of profile {profile}'s server: {err}")
                });
            }
        };
        let host = self.r.host.clone();
        let mut live = HashSet::new();
        for session in host.sessions().list().await {
            if !self.r.runs_here(&session, &self.server.profile).await {
                continue;
            }
            let root = host.sessions().conversation(session.id.as_str()).await;
            if !root.is_empty() {
                self.reconcile_session(ctx, &session, &root, &running).await;
                live.insert(root);
            }
        }
        self.calls
            .retain(|_, call| live.contains(&call.root) && running.contains(&call.root));
        self.queued.retain(|_, item| live.contains(&item.root));
        self.reconcile_compacts(ctx, compacts, &running).await;
    }

    async fn reconcile_session(
        &mut self,
        ctx: &CancelCtx,
        session: &Session,
        root: &str,
        running: &HashSet<String>,
    ) {
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        self.parents.insert(root.into(), String::new());
        self.turn(root);
        let (asks, forms) = match self.pending(&ctx, root, 0, &mut HashSet::new()).await {
            Ok(pending) => pending,
            Err(err) if is(&err, Known::NotFound) => return self.session_deleted(root).await,
            Err(err) => {
                let line =
                    format!("read the approvals and questions of conversation {root}: {err}");
                return self.r.logf(&line);
            }
        };
        let mut unanswered = BTreeMap::new();
        for ask in asks {
            if !self.approve(&ctx, root, &ask).await {
                let detail = ask.detail();
                unanswered.insert(ask.id, detail);
            }
        }
        let turn = self.turn(root);
        turn.asks = unanswered;
        turn.forms = forms.into_iter().map(|form| form.id).collect();
        if !turn.asks.is_empty() || !turn.forms.is_empty() {
            self.waiting(root).await;
        } else if running.contains(root) {
            turn.running = true;
            self.report(root, status(Turn::Running, None, true)).await;
        } else if turn.running || in_turn(&session.state) {
            self.settle(&ctx, root).await;
        }
    }

    async fn reconcile_compacts(
        &self,
        ctx: &CancelCtx,
        compacts: BTreeMap<String, PendingCompaction>,
        running: &HashSet<String>,
    ) {
        for (conversation, pending) in compacts {
            if running.contains(&conversation) {
                continue;
            }
            let last = {
                let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
                self.at.last(&ctx, &conversation, "compaction").await
            };
            let Some(pending) = self.r.compacted_if(&conversation, &pending.input) else {
                continue;
            };
            let lost = "OpenCode's event stream reconnected after compaction without reporting its outcome";
            let reason = match last {
                Ok(Some(last)) if last.id == message_id(&pending.input) => {
                    let target = asker(self.holder(&conversation).await, &pending);
                    if target.is_empty() {
                        continue;
                    }
                    self.compacting(target.clone(), false, "").await;
                    let compaction = Compaction {
                        input: pending.input,
                        ..Compaction::default()
                    };
                    self.r
                        .host
                        .events()
                        .compaction(target.as_str(), compaction)
                        .await;
                    continue;
                }
                Err(err) if !is(&err, Known::NotFound) => err.to_string(),
                _ => lost.into(),
            };
            self.lost_compaction(&conversation, pending, &reason).await;
        }
    }

    /// Reports how a turn ended that no event told the end of.
    pub async fn settle(&mut self, ctx: &CancelCtx, root: &str) {
        self.turn(root).running = false;
        self.drop_calls_for(root);
        self.usage(ctx, root, root).await;
        let mut recent = Recent::default();
        let read = self.read_recent(ctx, root, &mut recent).await;
        let (outcome, said) = recent.outcome(root);
        self.turn(root).said.clear();
        if let Err(err) = read {
            self.turn(root).said = said;
            let line = format!("read how conversation {root}'s turn ended: {err}");
            self.r.logf(&line);
            return self.report(root, status(Turn::Unknown, None, true)).await;
        }
        let holder = self.holder(root).await;
        let why = match outcome {
            TurnOutcome::Succeeded => None,
            TurnOutcome::Failed(why) => Some(stopped(Turn::Failed, true, why)),
            TurnOutcome::Interrupted => {
                Some(stopped(Turn::Aborted, true, "OpenCode stopped the turn"))
            }
            TurnOutcome::CutShort => Some(cut_short()),
        };
        match why {
            Some(why) => {
                self.report(root, why).await;
                self.report(root, status(Turn::Ended, None, true)).await;
            }
            None => {
                self.report(root, status(Turn::Ended, Some(said), true))
                    .await;
                if !holder.is_empty() {
                    self.r.host.events().replied(holder.as_str()).await;
                }
            }
        }
        if !holder.is_empty() {
            self.ready_to_compact(holder.as_str()).await;
        }
    }

    async fn read_recent(
        &self,
        ctx: &CancelCtx,
        root: &str,
        recent: &mut Recent,
    ) -> Result<(), Error> {
        recent.end = self.at.last(ctx, root, "idle").await?;
        recent.reply = self.at.last(ctx, root, "assistant").await?;
        recent.prompt = self.at.last(ctx, root, "user").await?;
        recent.synthetic = self.at.last(ctx, root, "synthetic").await?;
        Ok(())
    }

    pub async fn server_gone(&mut self) {
        let roots: Vec<String> = self.turns.keys().cloned().collect();
        for root in roots {
            if !self.is_current() {
                return;
            }
            let turn = self.turn(&root);
            if turn.running || !turn.asks.is_empty() || !turn.forms.is_empty() {
                self.report(&root, cut_short()).await;
                self.ended(&root, false).await;
            }
        }
        if !self.is_current() {
            return;
        }
        for (root, pending) in self.r.take_profile_compacts(&self.server.profile) {
            let reason = "OpenCode's server stopped during compaction";
            self.lost_compaction(&root, pending, reason).await;
        }
    }
}

fn edits(tool: &str) -> bool {
    matches!(tool, "write" | "edit")
}

/// The last message of each kind in a conversation.
#[derive(Default)]
struct Recent {
    end: Option<ServerMessage>,
    reply: Option<ServerMessage>,
    prompt: Option<ServerMessage>,
    synthetic: Option<ServerMessage>,
}

enum TurnOutcome {
    Succeeded,
    Failed(String),
    Interrupted,
    /// The turn has no end in the server.
    CutShort,
}

impl Recent {
    /// How the last turn ended, and what the agent said in it.
    fn outcome(self, root: &str) -> (TurnOutcome, String) {
        let instructions = instructions_id(root);
        let synthetic = self.synthetic.filter(|message| message.id != instructions);
        let prompts = [self.prompt, synthetic].into_iter().flatten();
        let prompted = prompts.map(|m| m.time.created).fold(0, i64::max);
        let replied = self.reply.as_ref().map(|reply| reply.time.created);
        let active = replied.map_or(prompted, |at| at.max(prompted));
        let reply = self.reply.filter(|reply| reply.time.created >= prompted);
        let said = reply.map_or(String::new(), |reply| reply.reply().into());
        let outcome = match self.end {
            Some(end) if active <= 0 || end.time.created >= active => match &end.outcome[..] {
                "succeeded" => TurnOutcome::Succeeded,
                "failed" => TurnOutcome::Failed(why_failed(end.error.as_ref())),
                "interrupted" => TurnOutcome::Interrupted,
                _ => TurnOutcome::CutShort,
            },
            None if active <= 0 => TurnOutcome::Succeeded,
            _ => TurnOutcome::CutShort,
        };
        (outcome, said)
    }
}
