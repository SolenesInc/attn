use std::collections::BTreeMap;
use std::future::ready;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use attn_adapters::chatdef::permission_mode;
use attn_adapters::claude::runs_model;
use attn_claude_sdk::claudesdk::{
    ApplyFlagSettingsRequest, Event, InterruptRequest, PERMISSION_MODE_ACCEPT_EDITS,
    PERMISSION_MODE_BYPASS_PERMISSIONS, Request, SetModelRequest, SetPermissionModeRequest,
    UserMessage, to_raw,
};
use attn_harness::Error;
use attn_harness::chatlog::{BackgroundTask, Data, End, Entry, Input, SessionRef};
use attn_harness::harness::TurnUse;
use attn_protocol::ChatPicture;
use attn_rt::CancelCtx;
use attn_rt::gojson::{self, is_default};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::effects::Fx;
use super::state::{Model, Saved, Steering};
use crate::approval;
use crate::chat::{
    self, Asked, Block, COMPACT_COMMAND, Chat, Convergence, Drift, Got, Offered, PumpOptions,
    Pumping, ReconcilePlan, Spawn, Spawning, Step, Tail, TailOptions, Turn, Watching, end_id,
    is_open, pump,
};

const PRIORITY_LATER: &str = "later";
const PRIORITY_NEXT: &str = "next";
const INTERRUPT_REF: &str = "interrupt";
pub(super) const SWITCH_REF: &str = "switch";
pub(super) const MODE_REF: &str = "mode";
const EFFORT_SETTING: &str = "effortLevel";

const NANOS_OF_MILLI: i64 = 1_000_000;

pub(super) struct Mapper {
    pub(super) chat: Arc<Chat>,
    /// The agent of the newest step, empty before the first.
    pub(super) agent: String,
    pub(super) tail: Tail,
    pub(super) turn: Turn,
    pub(super) compacted_in_run: bool,
    /// The state that the last step left, and the host of the journal that it is of.
    cached: Option<(String, Saved)>,
    core_rev: u64,
}

struct RunCompaction<'a>(&'a mut bool);

impl Watching for RunCompaction<'_> {
    fn observed(&mut self, entry: &Entry, advanced: bool, _turn: &mut Turn) {
        if !advanced {
            return;
        }
        match &*entry.data {
            Data::End(_) => *self.0 = false,
            Data::Notice(notice) if notice.compaction.is_some() => *self.0 = true,
            _ => {}
        }
    }
}

/// What a claude says it runs and offers, as the chat's log keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Config {
    #[serde(skip_serializing_if = "is_default")]
    pub(super) model: String,
    /// The ids of the models it lists. Empty in a chat that a daemon from before this field started.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) offered: Vec<String>,
    /// The tokens at which it compacts itself. Zero until it says so.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) compacts_at: i64,
}

impl Config {
    /// The id by which the CLI lists the model that it reports.
    pub(super) fn listed<'a>(&'a self, reported: &'a str) -> &'a str {
        let ids = || self.offered.iter().map(String::as_str);
        let listed = ids().find(|id| *id == reported);
        let listed = listed.or_else(|| ids().find(|id| runs_model(reported, id)));
        listed.unwrap_or(reported)
    }
}

pub(super) fn config_of(raw: &str) -> Config {
    gojson::read(raw.as_bytes()).unwrap_or_default()
}

/// The time in milliseconds at or after a time in nanoseconds, and zero for none.
fn wake_at(due: i64) -> i64 {
    match due {
        0 => 0,
        due => (due + NANOS_OF_MILLI - 1) / NANOS_OF_MILLI,
    }
}

/// Claude Code leaves bypassPermissions for a mode that asks only by way of acceptEdits.
fn modes_on_the_way(from: &str, to: &'static str) -> Vec<&'static str> {
    let by_way = from == PERMISSION_MODE_BYPASS_PERMISSIONS && to != PERMISSION_MODE_ACCEPT_EDITS;
    match by_way {
        true => vec![PERMISSION_MODE_ACCEPT_EDITS, to],
        false => vec![to],
    }
}

impl Mapper {
    pub(super) fn new(chat: Arc<Chat>) -> Mapper {
        Mapper {
            chat,
            agent: String::new(),
            tail: Tail::default(),
            turn: Turn::default(),
            compacted_in_run: false,
            cached: None,
            core_rev: 0,
        }
    }

    /// The time in nanoseconds, on the clock that stamps the program's lines.
    pub(super) fn now(&self) -> i64 {
        let now = self.chat.host().clock().wall();
        let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        since.as_nanos() as i64
    }

    async fn sync(&mut self, position: i64) -> Result<(), Error> {
        let opts = TailOptions {
            track_all_calls: true,
            ..TailOptions::default()
        };
        self.tail
            .sync(
                &self.chat,
                &self.agent,
                position,
                &mut self.turn,
                opts,
                &mut RunCompaction(&mut self.compacted_in_run),
            )
            .await
    }

    /// The state that the last step left, or for a mapper's first step on a journal the stored one.
    fn state(&mut self, raw: &[u8], journal: &str) -> Result<Saved, String> {
        if let Some((of, saved)) = self.cached.take()
            && of == journal
        {
            return Ok(saved);
        }
        let saved = Saved::decode(raw)?;
        self.core_rev = saved.core.rev();
        Ok(saved)
    }

    fn sync_turn(&mut self, saved: &Saved) {
        let runs = saved.core.run_open() || !saved.compact.is_empty();
        if !self.turn.open && runs {
            self.turn.reopen();
            self.turn.compact = saved.compact.clone();
            self.turn.compact_input.clone_from(&saved.compact_input);
        } else if self.turn.open && !saved.compact.is_empty() {
            self.turn.compact = saved.compact.clone();
            self.turn.compact_input.clone_from(&saved.compact_input);
        }
        if self.turn.open && saved.interrupted {
            (self.turn.cancelled, self.turn.stopped) = (true, true);
        }
    }

    async fn read(&mut self, st: &mut Step) -> Result<(), Error> {
        self.agent.clone_from(&st.agent.id);
        self.sync(st.head.position).await?;
        let raw = self.chat.log().state().await?;
        let journal = st.head.journal.host.clone();
        let saved = match self.state(&raw, &journal) {
            Ok(saved) => saved,
            Err(err) => {
                self.lost(st, &err).await;
                return Ok(());
            }
        };
        self.sync_turn(&saved);
        let received = std::mem::take(&mut st.got);
        let ctx = self.chat.host().life().ctx().clone();
        let mut fx = Fx::new(self, st, saved);
        for got in received {
            fx.at_place(Some(&got));
            match got.what {
                Got::Exited(exit) => fx.exited(exit).await,
                Got::Line { unterminated, .. } if unterminated => {}
                Got::Line { text, .. } => {
                    if !fx.m.turn.can_open(fx.st) {
                        continue;
                    }
                    let at = got.at * NANOS_OF_MILLI;
                    fx.feed(Event::Line { at, text }).await;
                }
            }
        }
        fx.at_place(None);
        if fx.exit.is_some() {
            approval::drop_all(&mut fx).await;
        } else {
            approval::answer(&mut fx).await;
            fx.drain().await;
        }
        fx.failed()?;
        let (due, now) = (fx.s.core.due(), fx.m.now());
        if due != 0 && due <= now {
            fx.feed(Event::Tick { at: now }).await;
        }
        if fx.exit.is_none() {
            fx.pump(&ctx).await?;
            fx.ask_beside().await;
            if fx.m.turn.can_open(fx.st) {
                fx.st.hold_inputs(fx.s.steering_inputs());
            }
            let idle = fx.s.core.ready()
                && !fx.refused
                && !fx.m.turn.open
                && fx.stored.is_empty()
                && fx.s.core.tasks().is_empty();
            fx.st.idle(idle);
            fx.ask_usage().await;
            fx.ask_compacts_at().await;
        }
        let background: Vec<BackgroundTask> = fx.in_background();
        fx.st.set_background(background);
        let (open, exited) = (fx.m.turn.open, fx.exit.is_some());
        fx.m.turn
            .report_activity(fx.st, open, exited, fx.quiet_compact, &fx.stored)
            .await;
        let asked = fx.has_to_answer();
        fx.st.has_asked(asked);
        fx.st.compacting(is_open(fx.m.tail.compaction()));
        fx.st.wake(wake_at(fx.s.core.due()));
        let rev = fx.s.core.rev();
        if fx.dirty || rev != fx.m.core_rev {
            fx.st.set_state(fx.s.encode()?);
            fx.m.core_rev = rev;
        }
        let saved = fx.s;
        self.cached = Some((journal, saved));
        Ok(())
    }

    /// Ends an agent whose stored state this build cannot read.
    async fn lost(&mut self, st: &mut Step, err: &str) {
        let line = format!("its state cannot drive the agent, so the agent ends: {err}");
        self.chat.logf(&line);
        for got in st.got.clone() {
            if got.exited().is_some() && self.turn.open {
                let end = End::cut_short("", self.tail.unreturned(&self.agent));
                let id = end_id(&self.agent, &got);
                self.end(st, id, end, got.at, false);
            }
        }
        st.set_background(Vec::new());
        if !st.ending() {
            st.stop();
        }
    }

    pub(super) fn end(&mut self, st: &mut Step, id: String, mut end: End, at: i64, quiet: bool) {
        if end.model.is_empty() {
            end.model = config_of(&st.head.agent_config).model;
        }
        let harness = self.chat.harness().id();
        self.turn.finish(st, id, end, at, harness, quiet);
        self.tail.forget_returned();
        self.compacted_in_run = false;
    }

    async fn is_working(&mut self) -> Result<bool, Error> {
        self.sync(0).await?;
        if self.turn.open {
            return Ok(true);
        }
        let raw = self.chat.log().state().await?;
        let saved = Saved::decode(&raw).ok();
        Ok(saved.is_some_and(|saved| saved.core.run_open() || !saved.compact.is_empty()))
    }

    async fn user_line(&self, line: UserLine<'_>) -> Result<UserMessage, Error> {
        let content = match (line.before, line.pictures) {
            ("", []) => Content::Text(line.text),
            (before, pictures) => {
                let before = (!before.is_empty()).then(|| Block::Text(before.into()));
                let blocks = chat::blocks(self.chat.log(), line.text, pictures).await?;
                let blocks = before.into_iter().chain(blocks);
                Content::Blocks(blocks.map(ContentBlock::from).collect())
            }
        };
        let message = UserMessageJson {
            kind: "user",
            message: UserContent {
                role: "user",
                content,
            },
            parent_tool_use_id: None,
            uuid: line.uuid,
            priority: line.priority,
            client_composed: line.composed,
        };
        Ok(UserMessage {
            raw: to_raw(&message),
        })
    }
}

#[derive(Default)]
struct UserLine<'a> {
    /// What the agent reads ahead of a command, which Claude Code runs only when a text block starts with it. Receipt
    /// (2.1.358, 2026-12-27): with a block ahead, it ran the skill and its answer used the block.
    before: &'a str,
    text: &'a str,
    pictures: &'a [ChatPicture],
    /// The words are not only the person's own.
    composed: bool,
    priority: &'a str,
    uuid: &'a str,
}

#[derive(Serialize)]
struct UserMessageJson<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    message: UserContent<'a>,
    parent_tool_use_id: Option<&'a str>,
    #[serde(skip_serializing_if = "str::is_empty")]
    uuid: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    priority: &'a str,
    #[serde(skip_serializing_if = "is_default")]
    client_composed: bool,
}

#[derive(Serialize)]
struct UserContent<'a> {
    role: &'a str,
    content: Content<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Content<'a> {
    Text(&'a str),
    Blocks(Vec<ContentBlock>),
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ContentBlock {
    Text { text: String },
    Image { source: ImageSource },
}

#[derive(Serialize)]
struct ImageSource {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: String,
    data: String,
}

impl From<Block> for ContentBlock {
    fn from(block: Block) -> ContentBlock {
        match block {
            Block::Text(text) => ContentBlock::Text { text },
            Block::Picture { media_type, data } => ContentBlock::Image {
                source: ImageSource {
                    kind: "base64",
                    media_type,
                    data,
                },
            },
        }
    }
}

/// The id of a message to a running turn: the same again when the step that sends it is made again.
fn steer_uuid(input: &str, position: i64) -> String {
    let name = format!("{input}/{position}");
    Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes()).to_string()
}

impl chat::Mapper for Mapper {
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
        Box::pin(self.is_working())
    }

    fn offered(&self, agent_config: &str) -> Offered {
        let config = config_of(agent_config);
        Offered {
            current: config.listed(&config.model).into(),
            models: Some(config.offered).filter(|models| !models.is_empty()),
        }
    }

    fn compacts_at(&self, agent_config: &str, _: &str) -> Option<i64> {
        Some(config_of(agent_config).compacts_at).filter(|at| *at > 0)
    }

    /// Nothing is ever cut out of a session: the cut opens a copy of it.
    fn keep<'a>(
        &'a mut self,
        _: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionRef>, Error>> {
        let kept = SessionRef {
            session: session.into(),
            ..SessionRef::default()
        };
        Box::pin(ready(Ok(Some(kept))))
    }

    fn cut<'a>(
        &'a mut self,
        _: &'a CancelCtx,
        session: &'a str,
        at: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<SessionRef, Error>> {
        let cut = SessionRef {
            session: session.into(),
            at: at.into(),
        };
        Box::pin(ready(Ok(cut)))
    }

    fn runs_model(&self, reported: &str, id: &str) -> bool {
        runs_model(reported, id)
    }
}

impl Fx<'_> {
    async fn pump(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        if !self.s.core.ready() || self.refused {
            return Ok(());
        }
        if self.s.mode_switching.is_empty()
            && let Some(to) = self.st.pending_permission_mode()
        {
            let from = self.st.applied.agent_mode.clone();
            let steps = modes_on_the_way(&from, to);
            if let Some(&step) = steps.first() {
                let generation = self.st.head.mode_pick.generation;
                let chat_mode = match step == to {
                    true => self.st.permission_mode(),
                    false => permission_mode::ACCEPT_EDITS,
                };
                self.s.mode_switching = step.into();
                self.dirty = true;
                let reference = format!(
                    "{MODE_REF}/{}/{generation}/{chat_mode}/{step}",
                    self.st.head.position
                );
                let request = SetPermissionModeRequest { mode: step.into() };
                self.feed(self.call_core(reference, request.into())).await;
                self.failed()?;
            }
        }
        let open = self.m.turn.open;
        let opts = PumpOptions {
            ready: true,
            active_turn: open,
            can_send_while_open: self.s.replied && !self.s.core.tasks().is_empty(),
            steers: self.m.turn.compact.is_empty(),
            unanswered: self.s.steering_inputs(),
            stop_on_switch: false,
        };
        let mut stored = std::mem::take(&mut self.stored);
        let pumped = pump(self, ctx, &mut stored, opts).await;
        self.stored = stored;
        pumped?;
        self.failed()
    }

    async fn send_message(&mut self, line: UserLine<'_>) -> Result<(), Error> {
        let message = self.m.user_line(line).await?;
        let at = self.m.now();
        self.feed(Event::Send { at, message }).await;
        self.failed()
    }

    /// What Claude Code answers without a model. The core has its own limit for the setup.
    fn has_to_answer(&self) -> Option<Asked> {
        if self.exit.is_some() {
            return None;
        }
        if self.s.core.run_open() {
            return (self.s.interrupted).then(|| Asked::to_stop(""));
        }
        if let Some(next) = self.s.switching.as_ref() {
            let next = format!("{} {}", next.id, next.effort);
            return Some(Asked::new("a change of its model", next));
        }
        (!self.s.mode_switching.is_empty())
            .then(|| Asked::new("a change of its mode", self.s.mode_switching.clone()))
    }

    async fn ask_for(&mut self, next: Model, request: Request) {
        self.s.switching = Some(next);
        self.dirty = true;
        let reference = format!("{SWITCH_REF}/{}", self.st.head.model_pick.generation);
        self.feed(self.call_core(reference, request)).await;
    }
}

impl Pumping for Fx<'_> {
    fn turn(&mut self) -> (&mut Turn, &mut Step) {
        (&mut self.m.turn, self.st)
    }

    async fn cancel_holds(&mut self) {
        approval::cancel(self).await;
        self.drain().await;
    }

    async fn send_cancel(&mut self) -> Result<bool, Error> {
        self.failed()?;
        if !self.s.core.run_open() || self.s.interrupted {
            return Ok(self.s.interrupted);
        }
        let reference = format!("{INTERRUPT_REF}/{}", self.st.head.position);
        let request = InterruptRequest {
            cancel_queued: true,
        };
        self.feed(self.call_core(reference, request.into())).await;
        self.s.interrupted = true;
        self.dirty = true;
        self.failed()?;
        Ok(true)
    }

    async fn steer(
        &mut self,
        _: &mut Vec<Input>,
        prompt: Input,
        parts: Vec<Input>,
    ) -> Result<(), Error> {
        let uuid = steer_uuid(&prompt.id, self.st.head.position);
        let line = UserLine {
            before: "",
            text: &prompt.text,
            pictures: &prompt.pictures,
            composed: prompt.author.id == chat::ATTN_AUTHOR,
            priority: match prompt.turn {
                TurnUse::Steer => PRIORITY_NEXT,
                _ => PRIORITY_LATER,
            },
            uuid: &uuid,
        };
        self.send_message(line).await?;
        let carried = parts.into_iter().map(|part| Steering {
            input: part.id,
            uuid: uuid.clone(),
        });
        self.s.steering.extend(carried);
        self.dirty = true;
        Ok(())
    }

    async fn reconcile(&mut self, drift: Drift, _: bool, _: bool) -> Result<ReconcilePlan, Error> {
        if self.s.switching.is_some() {
            return Ok(Convergence::Converging.into());
        }
        let rests = !self.m.turn.open && self.s.core.tasks().is_empty();
        if rests && (drift.instructions || drift.tools) {
            return Ok(Convergence::RestartWhenIdle.into());
        }
        let now = self.running();
        let desired = &self.st.desired;
        if drift.model {
            let next = Model {
                id: desired.model.id().into(),
                effort: String::new(),
            };
            let model = Some(desired.model.id().into());
            self.ask_for(next, SetModelRequest { model }.into()).await;
            return Ok(Convergence::Converging.into());
        }
        if drift.effort {
            let next = Model {
                id: now.id,
                effort: desired.effort.clone(),
            };
            let effort = BTreeMap::from([(EFFORT_SETTING, &desired.effort)]);
            let settings = Some(to_raw(&effort));
            self.ask_for(next, ApplyFlagSettingsRequest { settings }.into())
                .await;
            return Ok(Convergence::Converging.into());
        }
        Ok(Convergence::Converged.into())
    }

    async fn send(
        &mut self,
        prompt: &Input,
        _: &ReconcilePlan,
        preface: &str,
    ) -> Result<(), Error> {
        let mut line = UserLine {
            text: &prompt.text,
            pictures: &prompt.pictures,
            composed: prompt.author.id == chat::ATTN_AUTHOR,
            ..UserLine::default()
        };
        let told = [preface, &prompt.text].join("\n\n");
        if !prompt.compact.is_empty() {
            (line.text, line.composed) = (COMPACT_COMMAND, false);
        } else if !line.composed && prompt.text.starts_with('/') {
            line.before = preface;
        } else if !preface.is_empty() {
            (line.text, line.composed) = (&told, true);
        }
        self.send_message(line).await
    }

    fn after_send(&mut self, prompt: &Input) {
        self.s.sent = self.sent;
        self.s.sent_input.clone_from(&prompt.id);
        self.s.replied = false;
        self.s.compact = prompt.compact.clone();
        self.s.compact_input = match prompt.compact.is_empty() {
            true => String::new(),
            false => prompt.id.clone(),
        };
        self.dirty = true;
    }
}
