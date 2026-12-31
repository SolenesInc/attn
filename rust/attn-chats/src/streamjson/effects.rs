use attn_adapters::claude::{ClaudeModelInfo, listed_ids};
use attn_adapters::release;
use attn_claude_sdk::approvaljudge;
use attn_claude_sdk::claudesdk::{
    self, Ask, COMMAND_CANCELLED, COMMAND_QUEUED, CanUseToolRequest, Cancel, CommandLifecycle,
    Effects, Ended, Error as SdkError, Event, FLOOR, INITIALIZE_REF, InboundRequest, Message,
    PERMISSION_ALLOW, PERMISSION_DENY, PermissionResult, Raw, Refused, Request, Resolve, RunEnd,
    RunEnded, RunOpened, Task, Write, Yield, to_raw,
};
use attn_harness::chatlog::{
    self, Add, Approval, Call, Change, CompactTrigger, Data, End, Failure, FailureKind, Input,
    InputChange, Notice, NoticeEvent, Outcome, STOP_UNSENT, ToolKind,
};
use attn_harness::harness::BotTold;
use attn_harness::{Error, RawJson};
use attn_rt::gojson::{self, from_json, is_default};
use attn_rt::{golang, pausepoint};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::beside::{BESIDE_REF, side_answer};
use super::compaction::COMPACTS_AT_REF;
use super::ends::Tokens;
use super::limits::give_reason;
use super::mapper::{Config, MODE_REF, Mapper, SWITCH_REF, config_of};
use super::notices::WireSlashCommand;
use super::state::{Model, Saved};
use super::usage::USAGE_REF;
use crate::approval::{self, Decision, Port};
use crate::chat::{
    Exit, Received, Step, call_id, end_id, has_work, not_started, passed_to, unsent,
};
use crate::points;

const RESUME_TARGET_NOT_FOUND: &str = "resume_target_not_found";

const NANOS_OF_MILLI: i64 = 1_000_000;

pub(super) fn read<T: DeserializeOwned>(raw: &str) -> Option<T> {
    gojson::read(raw.as_bytes())
}

/// Where in the agent's journal the line ends that the step now reads, and when the agent wrote it.
#[derive(Default)]
struct Place {
    end: i64,
    at: i64,
    end_id: String,
}

/// What the contract core knew before the event that it now steps, as its effects see it.
#[derive(Default)]
struct Before {
    ready: bool,
    tasks: Vec<Task>,
}

/// What one step makes of the contract core's effects.
pub(super) struct Fx<'a> {
    pub(super) m: &'a mut Mapper,
    pub(super) st: &'a mut Step,
    pub(super) s: Saved,
    pub(super) stored: Vec<Input>,
    pub(super) exit: Option<Exit>,
    pub(super) dirty: bool,
    pub(super) refused: bool,
    pub(super) quiet_compact: bool,
    /// A run that the model answered ended in this step.
    pub(super) answered_run: bool,
    pub(super) sent: i64,
    pub(super) err: Option<Error>,
    got: Place,
    before: Before,
    answers: Vec<claudesdk::Answer>,
}

struct ClosedRun {
    compact: CompactTrigger,
    compact_input: String,
    newest: String,
}

/// The effects of one step of the core, in their order.
enum Effect {
    Write(Write),
    Yield(Box<Message>),
    Ask(Box<Ask>),
    Cancel(Cancel),
    Resolve(Resolve),
    RunOpened,
    RunEnded(Box<RunEnded>),
    Refused(Refused),
    Ended(Ended),
}

#[derive(Default)]
struct Decided(Vec<Effect>);

impl Effects for Decided {
    fn write(&mut self, write: Write) {
        self.0.push(Effect::Write(write));
    }

    fn yield_message(&mut self, yielded: Yield) {
        self.0.push(Effect::Yield(Box::new(yielded.message)));
    }

    fn ask(&mut self, ask: Ask) {
        self.0.push(Effect::Ask(Box::new(ask)));
    }

    fn cancel(&mut self, cancel: Cancel) {
        self.0.push(Effect::Cancel(cancel));
    }

    fn resolve(&mut self, resolve: Resolve) {
        self.0.push(Effect::Resolve(resolve));
    }

    fn run_opened(&mut self, _: RunOpened) {
        self.0.push(Effect::RunOpened);
    }

    fn run_ended(&mut self, run: RunEnded) {
        self.0.push(Effect::RunEnded(Box::new(run)));
    }

    fn close_input(&mut self) {}

    fn refused(&mut self, refused: Refused) {
        self.0.push(Effect::Refused(refused));
    }

    fn ended(&mut self, ended: Ended) {
        self.0.push(Effect::Ended(ended));
    }
}

/// The lines that a start of the core writes.
pub(super) fn begin(
    launch: &claudesdk::Launch,
    beginning: claudesdk::Beginning,
) -> (claudesdk::State, Vec<String>) {
    let mut to = Decided::default();
    let core = claudesdk::begin(launch, beginning, &mut to);
    let lines = to.0.into_iter().filter_map(|effect| match effect {
        Effect::Write(write) => Some(write.line),
        _ => None,
    });
    (core, lines.collect())
}

from_json! {
    struct SystemInit {
        session_id: String,
        model: String,
        effort: Option<String>,
    }

    struct KeptMessage {
        uuid: String,
        parent_tool_use_id: Option<String>,
    }

    struct Initialized {
        claude_code_version: String,
        models: Vec<ClaudeModelInfo>,
        commands: Option<Vec<WireSlashCommand>>,
    }
}

/// A can_use_tool request that the chat holds.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct HeldAsk {
    id: String,
    #[serde(skip_serializing_if = "is_default")]
    input: RawJson,
}

fn lasting_subject(call: &Call) -> approvaljudge::Call {
    if call.tool == ToolKind::EXECUTE {
        approval::shell(passed_to(call), &["command"])
    } else if call.tool == ToolKind::FETCH {
        approval::fetch(passed_to(call))
    } else {
        approval::tool(&call.name)
    }
}

impl<'a> Fx<'a> {
    pub(super) fn new(m: &'a mut Mapper, st: &'a mut Step, s: Saved) -> Fx<'a> {
        Fx {
            stored: st.stored.clone(),
            m,
            st,
            s,
            exit: None,
            dirty: false,
            refused: false,
            quiet_compact: false,
            answered_run: false,
            sent: 0,
            err: None,
            got: Place::default(),
            before: Before::default(),
            answers: Vec::new(),
        }
    }

    pub(super) fn fail(&mut self, err: Error) {
        self.err.get_or_insert(err);
    }

    pub(super) fn failed(&mut self) -> Result<(), Error> {
        self.err.take().map_or(Ok(()), Err)
    }

    /// What the effects from here on are about: a line or an exit of the agent, or nothing that it wrote.
    pub(super) fn at_place(&mut self, got: Option<&Received>) {
        self.got = got.map_or_else(Place::default, |got| Place {
            end: got.end,
            at: got.at,
            end_id: end_id(&self.m.agent, got),
        });
    }

    pub(super) async fn feed(&mut self, event: Event) {
        self.step(event).await;
        self.drain().await;
    }

    /// Gives the core the answers that came up while it stepped.
    pub(super) async fn drain(&mut self) {
        while !self.answers.is_empty() {
            let next = self.answers.remove(0);
            self.step(Event::Answer(next)).await;
        }
    }

    async fn step(&mut self, event: Event) {
        let core = std::mem::take(&mut self.s.core);
        self.before = Before {
            ready: core.ready(),
            tasks: core.tasks(),
        };
        let mut to = Decided::default();
        self.s.core = claudesdk::step(core, event, &mut to);
        for effect in to.0 {
            self.apply(effect).await;
        }
    }

    async fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::Write(write) => self.sent = self.st.send(write.line),
            Effect::Yield(message) => self.yielded(&message).await,
            Effect::Ask(ask) => self.asked(*ask).await,
            Effect::Cancel(cancel) => self.cancelled(&cancel.id).await,
            Effect::Resolve(resolve) => self.resolved(resolve).await,
            Effect::RunOpened => self.run_opened(),
            Effect::RunEnded(ended) => self.run_ended(&ended),
            Effect::Refused(refused) => {
                let line = format!("the contract core refused a step: {}", refused.error);
                self.m.chat.logf(&line);
            }
            Effect::Ended(ended) => self.ended(ended).await,
        }
    }

    pub(super) fn at(&self) -> i64 {
        match self.got.at {
            0 => self.st.now(),
            at => at,
        }
    }

    pub(super) fn end(&self) -> i64 {
        self.got.end
    }

    pub(super) fn known_tasks(&self) -> &[Task] {
        &self.before.tasks
    }

    fn end_id(&self) -> String {
        if !self.got.end_id.is_empty() {
            return self.got.end_id.clone();
        }
        let after = self.st.head.journal.offset;
        format!("end/{}/after/{after}", self.m.agent)
    }

    pub(super) async fn exited(&mut self, exit: Exit) {
        self.exit = Some(exit.clone());
        let event = claudesdk::Exited {
            at: self.got.at * NANOS_OF_MILLI,
            code: (!exit.host_gone).then_some(exit.code),
            signal: match exit.host_gone {
                true => "harness host gone".into(),
                false => String::new(),
            },
            stderr: exit.stderr.clone(),
        };
        self.feed(Event::Exited(event)).await;
        let was_request_compact =
            self.s.compact == CompactTrigger::REQUEST || !self.s.compact_input.is_empty();
        let compact_input = std::mem::take(&mut self.s.compact_input);
        let quiet = std::mem::take(&mut self.s.compact) == CompactTrigger::IDLE;
        if !compact_input.is_empty() || quiet || was_request_compact {
            self.dirty = true;
        }
        self.quiet_compact |= quiet;
        if self.m.turn.open {
            let (id, mut end, at) = (self.end_id(), self.exit_end(), self.at());
            self.settle_request_compaction(
                &mut end,
                &compact_input,
                was_request_compact,
                "agent exited during compaction",
            );
            self.m.end(self.st, id, end, at, quiet);
        } else {
            self.close_compaction_with(if was_request_compact {
                "agent exited during compaction"
            } else {
                ""
            });
            if !compact_input.is_empty() {
                self.st
                    .compacted(&compact_input, "agent exited during compaction");
            }
        }
        let agent = &self.m.agent;
        if !exit.stderr.is_empty() {
            let line = format!("agent {agent} exited {}: {}", exit.code, exit.stderr);
            self.m.chat.logf(&line);
        } else if exit.host_gone {
            let line = format!("agent {agent} exited: harness host gone");
            self.m.chat.logf(&line);
        }
    }

    fn exit_end(&mut self) -> End {
        if self
            .exit
            .as_ref()
            .is_some_and(|exit| self.s.sent > exit.read)
        {
            if !self.s.sent_input.is_empty() {
                let unread = InputChange::MarkUnsent(self.s.sent_input.clone());
                self.st.input(unread);
            }
            let why = "Claude Code ended before it read these words";
            return End {
                stop_reason: STOP_UNSENT.into(),
                ..End::failed(Failure::new(FailureKind::AgentExited, why))
            };
        }
        End::cut_short("", self.m.tail.unreturned(&self.m.agent))
    }

    /// Remembers the newest message that the session keeps in its own line, which no subagent's message is.
    fn heard(&mut self, message: &Message) {
        if !matches!(
            message.kind().as_str(),
            "assistant" | "user" | "system/compact_boundary"
        ) {
            return;
        }
        let kept: KeptMessage = read(message.raw.get()).unwrap_or_default();
        if kept.parent_tool_use_id.is_none() && !kept.uuid.is_empty() {
            self.s.newest = kept.uuid;
            self.dirty = true;
        }
    }

    async fn yielded(&mut self, message: &Message) {
        self.heard(message);
        if message.kind() == "system/init" {
            return self.system_init(message.raw.get()).await;
        }
        if let Some(lifecycle) = message.command_lifecycle() {
            return self.steered(&lifecycle).await;
        }
        if self.task(message).await || self.notice(message) || self.rate_limit(message) {
            return;
        }
        if let Some(partial) = message.partial_assistant() {
            return self.streamed(&partial).await;
        }
        if let Some(reply) = message.assistant() {
            self.limited_reply(&reply);
            self.model_replied(&reply);
            return self.assistant(&reply).await;
        }
        if let Some(user) = message.user() {
            self.tool_results(&user).await;
            return self.replayed(&user);
        }
        if let Some(output) = message.local_command_output() {
            return self.local_command(&output);
        }
        if message.frame_type == "result" {
            self.s.replied = true;
            self.dirty = true;
        }
    }

    /// Marks the inputs that a message to the running turn carried as taken, once the program says that it took it.
    async fn steered(&mut self, lifecycle: &CommandLifecycle) {
        let uuid = &lifecycle.command_uuid;
        let carried = |sent: &super::state::Steering| sent.uuid == *uuid;
        let Some(first) = self.s.steering.iter().position(carried) else {
            return;
        };
        if lifecycle.state == COMMAND_QUEUED {
            return;
        }
        let prompt = self.s.steering[first].input.clone();
        let sent = std::mem::take(&mut self.s.steering);
        let (taken, waiting) = sent.into_iter().partition(carried);
        self.s.steering = waiting;
        self.dirty = true;
        if lifecycle.state == COMMAND_CANCELLED {
            return;
        }
        let taken: Vec<super::state::Steering> = taken;
        for sent in taken {
            let Some(input) = self.st.stored_input(&sent.input, &self.stored).await else {
                continue;
            };
            let (at, stored) = (self.at(), &mut self.stored);
            let turn = &mut self.m.turn;
            turn.take(self.st, stored, &input, &prompt, BotTold::default(), at)
                .await;
            self.s.replied = false;
        }
    }

    async fn system_init(&mut self, raw: &str) {
        let init: SystemInit = read(raw).unwrap_or_default();
        if !init.session_id.is_empty() && init.session_id != self.st.head.agent_session {
            self.st.set_agent_session(init.session_id);
        }
        self.set_config(|config| config.model.clone_from(&init.model));
        self.model_reported(&init.model, init.effort.as_deref())
            .await;
    }

    pub(super) fn set_config(&mut self, change: impl FnOnce(&mut Config)) {
        let before = config_of(&self.st.head.agent_config);
        let mut config = before.clone();
        change(&mut config);
        if config == before {
            return;
        }
        if let Ok(raw) = golang::json(&config) {
            self.st.set_agent_config(&raw[..]);
            self.st.head.agent_config = raw;
        }
    }

    async fn asked(&mut self, ask: Ask) {
        let request = match ask.request {
            InboundRequest::CanUseTool(request) => request,
            other => {
                let error = format!("attn answers no {}", other.subtype());
                self.answers.push(claudesdk::Answer {
                    id: ask.id,
                    error,
                    ..claudesdk::Answer::default()
                });
                return;
            }
        };
        let input = request.tool_input.as_ref();
        let held = HeldAsk {
            id: ask.id.clone(),
            input: RawJson::new(input.map_or("", |input| input.get())),
        };
        let held = match golang::json(&held) {
            Ok(held) => RawJson::new(held),
            Err(err) => {
                self.answers.push(claudesdk::Answer {
                    id: ask.id,
                    error: err.to_string(),
                    ..claudesdk::Answer::default()
                });
                return;
            }
        };
        let (id, call) = self.held_call(&request).await;
        let subject = lasting_subject(&call);
        let reason = request.options.decision_reason.unwrap_or_default();
        approval::ask(self, &id, Some(subject), &reason, held).await;
    }

    async fn held_call(&mut self, ask: &CanUseToolRequest) -> (String, Call) {
        let tool_use = &ask.options.tool_use_id;
        let id = call_id(&self.m.agent, tool_use);
        if let Some(call) = self.call(tool_use).await {
            return (id, call);
        }
        let input = ask.tool_input.as_ref().map_or("", |input| input.get());
        self.call_input(tool_use, &ask.tool_name, input, "").await;
        (id, self.call(tool_use).await.unwrap_or_default())
    }

    /// The program no longer waits for the answer that the chat holds.
    async fn cancelled(&mut self, id: &str) {
        for hold in self.st.holds() {
            let asked: Option<HeldAsk> = read(hold.request.text());
            if asked.is_some_and(|asked| asked.id == id) {
                approval::withdraw(self, &hold.call).await;
            }
        }
    }

    async fn resolved(&mut self, resolve: Resolve) {
        let reference = &resolve.reference[..];
        match resolve.result {
            result
                if let Some(pick_gen) = reference
                    .strip_prefix(&format!("{SWITCH_REF}/"))
                    .and_then(|g| g.parse::<i64>().ok()) =>
            {
                self.switched(result.err(), pick_gen).await;
            }
            _ if reference == SWITCH_REF => {
                self.s.switching = None;
                self.dirty = true;
            }
            result if reference == USAGE_REF => self.used(result).await,
            Ok(answer) if reference == COMPACTS_AT_REF => self.told_compacts_at(answer.as_ref()),
            Err(err) if err.unanswered() => {}
            result if let Some(question) = reference.strip_prefix(BESIDE_REF) => {
                let answer = result.map_err(|err| err.to_string()).and_then(side_answer);
                self.st.answered_beside(question, answer);
            }
            Err(err) if reference == INITIALIZE_REF => {
                let kind = match err {
                    SdkError::InitializeTimeout { .. } => FailureKind::AgentSilent,
                    _ => FailureKind::NotStarted,
                };
                self.refuse(kind, &err.to_string()).await;
            }
            Ok(answer) if reference == INITIALIZE_REF => self.initialized(answer).await,
            result if let Some((pick_gen, chat_mode, mode)) = parse_mode_ref(reference) => {
                self.s.mode_switching.clear();
                self.dirty = true;
                match result {
                    Ok(_) => {
                        let final_step = pick_gen == self.st.head.mode_pick.generation
                            && mode == self.st.desired_agent_mode();
                        self.st
                            .confirm_permission_mode(mode, pick_gen, chat_mode, final_step);
                    }
                    Err(err) => {
                        let id = format!("{}/{reference}", self.m.agent);
                        let at = self.at();
                        self.st
                            .permission_mode_refused(&id, at, &err.to_string(), pick_gen, mode);
                    }
                }
            }
            Err(err) => {
                let line = format!("Claude Code refused {reference}: {err}");
                self.m.chat.logf(&line);
            }
            Ok(_) => {}
        }
    }

    pub(super) fn call_core(&self, reference: impl Into<String>, request: Request) -> Event {
        Event::Call(claudesdk::Call {
            at: self.m.now(),
            reference: reference.into(),
            request,
        })
    }

    async fn switched(&mut self, refused: Option<SdkError>, pick_gen: i64) {
        let asked = self.s.switching.take().unwrap_or_default();
        self.dirty = true;
        match refused {
            Some(err) if err.unanswered() => {}
            None => {
                let mut applied = self.st.applied.clone();
                applied.model.clone_from(&asked.id);
                applied.effort.clone_from(&asked.effort);
                self.st.set_applied(applied);
                self.s.model = asked;
            }
            Some(err) => {
                let line = format!("Claude Code refused to switch to {asked:?}: {err}");
                self.m.chat.logf(&line);
                let now = self.running();
                let why = format!("could not switch the model: {err}");
                self.settle_model(
                    &now.id,
                    &now.effort,
                    &why,
                    Some((pick_gen, err.to_string())),
                )
                .await;
            }
        }
    }

    pub(super) fn running(&self) -> Model {
        let mut now = Model {
            id: self.st.applied.model.clone(),
            effort: self.st.applied.effort.clone(),
        };
        if now.id.is_empty() {
            now = self.s.model.clone();
        }
        if now.id.is_empty() {
            let config = config_of(&self.st.head.agent_config);
            now.id = config.listed(&config.model).into();
        }
        now
    }

    pub(super) async fn settle_model(
        &mut self,
        model: &str,
        effort: &str,
        text: &str,
        failed: Option<(i64, String)>,
    ) {
        let harness = self.m.chat.harness().id().clone();
        let notice = (!text.is_empty()).then(|| {
            let agent = &self.m.agent;
            let id = match self.end() {
                0 => format!("model/{agent}/after/{}", self.m.tail.last()),
                end => format!("model/{agent}/{end}"),
            };
            let now = chatlog::Model {
                harness: harness.clone(),
                id: model.into(),
                effort: effort.into(),
            };
            let notice = Notice {
                event: NoticeEvent::MODEL,
                text: text.into(),
                model: Some(now),
                at: self.at(),
                ..Notice::default()
            };
            Add {
                id,
                data: Data::Notice(notice),
            }
        });
        self.st
            .settle_model(&harness, model, effort, notice, failed);
        pausepoint::at(points::STREAM_JSON_MODEL_NOTED).await;
    }

    async fn initialized(&mut self, answer: Option<Raw>) {
        let answer = answer.as_ref().map_or("", |answer| answer.get());
        let init: Initialized = read(answer).unwrap_or_default();
        if release::older(&init.claude_code_version, FLOOR) {
            let old = SdkError::TooOld {
                found: init.claude_code_version,
                floor: FLOOR.into(),
            };
            return self.refuse(FailureKind::NotStarted, &old.to_string()).await;
        }
        let offered = listed_ids(init.models);
        self.set_config(|config| config.offered = offered);
        if let Some(commands) = init.commands {
            self.set_commands(commands);
        }
    }

    /// Ends an agent that cannot run this chat, and gives back every input that it did not take.
    async fn refuse(&mut self, kind: FailureKind, why: &str) {
        if self.refused {
            return;
        }
        let line = format!("the agent cannot run this chat: {why}");
        self.m.chat.logf(&line);
        self.refused = true;
        let failure = Failure::new(kind, why);
        let end = not_started(self.m.chat.harness().id(), &self.st.head, failure);
        self.give_back(&end);
        self.st.refuse_start(end.why());
        if self.exit.is_none() && !self.st.ending() {
            self.st.stop();
        }
    }

    fn give_back(&mut self, end: &End) {
        let stored = std::mem::take(&mut self.stored);
        self.m.turn.turned |= has_work(&stored);
        let (inputs, entries) = unsent(&stored, end, self.at());
        for input in inputs {
            self.st.input(input);
        }
        for entry in entries {
            self.st.change(entry);
        }
        for input in stored.iter().filter(|input| !input.compact.is_empty()) {
            self.st.compacted(&input.id, &end.why());
        }
    }

    fn run_opened(&mut self) {
        if self.before.ready && !self.m.turn.open {
            self.m
                .turn
                .begin_own(self.s.compact == CompactTrigger::IDLE);
        }
    }

    /// Clears what the state keeps of the run, and gives the compaction that it ran.
    fn close_run(&mut self) -> ClosedRun {
        self.dirty = true;
        (self.s.sent, self.s.replied, self.s.interrupted) = (0, false, false);
        self.s.sent_input.clear();
        (self.s.tokens, self.s.limit) = (Tokens::default(), None);
        self.s.reply_error.clear();
        self.s.retry.clear();
        ClosedRun {
            compact: std::mem::take(&mut self.s.compact),
            compact_input: std::mem::take(&mut self.s.compact_input),
            newest: std::mem::take(&mut self.s.newest),
        }
    }

    fn run_ended(&mut self, ended: &RunEnded) {
        self.quiet_compact |= self.s.compact == CompactTrigger::IDLE;
        if !self.m.turn.open {
            let run = self.close_run();
            self.close_compaction();
            self.st
                .compacted(&run.compact_input, "compaction did not run");
            return;
        }
        let mut end = match (&ended.by, &ended.result) {
            (RunEnd::Exit, _) => self.exit_end(),
            (_, Some(result)) => {
                let last_call: Tokens = self.s.tokens;
                let mut end = self.result_end(result.raw.get(), last_call);
                give_reason(self.s.limit.clone(), &mut end);
                end
            }
            (by, None) => End {
                stop_reason: run_end_name(*by).into(),
                ..End::failed(Failure::new(
                    FailureKind::Unknown,
                    "Claude Code ended the run without a result",
                ))
            },
        };
        let run = self.close_run();
        let was_request_compact =
            run.compact == CompactTrigger::REQUEST || !run.compact_input.is_empty();
        self.settle_request_compaction(&mut end, &run.compact_input, was_request_compact, "");
        let quiet = run.compact == CompactTrigger::IDLE;
        self.answered_run |= end.context.is_some();
        let failed = end.failure.is_some();
        let (id, at) = (self.end_id(), self.at());
        self.m.end(self.st, id, end, at, quiet);
        if !run.newest.is_empty() {
            self.st.mark(run.newest);
        }
        if failed
            && !self.s.steering.is_empty()
            && self.s.core.tasks().is_empty()
            && !self.st.ending()
        {
            self.st.stop();
        }
    }

    fn settle_request_compaction(
        &mut self,
        end: &mut End,
        compact_input: &str,
        was_request_compact: bool,
        fallback_why: &str,
    ) {
        let why = match was_request_compact {
            true if !end.why().is_empty() => end.why(),
            true => fallback_why.into(),
            false => String::new(),
        };
        self.close_compaction_with(&why);
        if !was_request_compact {
            return;
        }
        let failed = self.compaction_failure(end, fallback_why);
        if !compact_input.is_empty() {
            self.st.compacted(compact_input, &failed);
        }
        if !failed.is_empty() && !self.m.compacted_in_run {
            let of = chatlog::Compaction {
                trigger: CompactTrigger::REQUEST,
                message: failed,
                ..chatlog::Compaction::default()
            };
            self.start_compaction(NoticeEvent::COMPACTION_FAILED, of);
        }
        if end.outcome != Outcome::ANSWERED
            && end.outcome != Outcome::INTERRUPTED
            && !end.compact_has_own_fix()
        {
            (end.outcome, end.not_started) = (Outcome::ANSWERED, false);
            end.stop_reason.clear();
            end.failure = None;
        }
    }

    fn compaction_failure(&self, end: &End, fallback_why: &str) -> String {
        let or_failed = |why: String| match why.is_empty() {
            true => "compaction failed".into(),
            false => why,
        };
        if self.m.compacted_in_run
            && let Some(compaction) = self.m.tail.compaction()
        {
            if *compaction.event() == NoticeEvent::COMPACTION_FAILED {
                return or_failed(compaction.of().message);
            }
            if *compaction.event() == NoticeEvent::COMPACTED {
                return String::new();
            }
        }
        if end.outcome != Outcome::ANSWERED {
            let why = match end.why().is_empty() {
                true => fallback_why.into(),
                false => end.why(),
            };
            return or_failed(why);
        }
        String::new()
    }

    async fn ended(&mut self, ended: Ended) {
        if let Some(SdkError::Exit(exit)) = &ended.error
            && exit.startup_failure_reason == RESUME_TARGET_NOT_FOUND
        {
            return self.lost_session();
        }
        if let Some(exit) = &self.exit {
            let host_gone = exit.host_gone;
            if self.st.ending() || self.st.switching() {
                return;
            }
            if host_gone && self.stored.is_empty() {
                return;
            }
        }
        match ended.error {
            Some(err) if self.exit.is_none() || !self.before.ready => {
                self.refuse(FailureKind::NotStarted, &err.to_string()).await;
            }
            _ if self.exit.is_some() && !self.before.ready && !self.stored.is_empty() => {
                self.refuse(FailureKind::NotStarted, "exited before initializing")
                    .await;
            }
            _ => {}
        }
    }

    fn lost_session(&mut self) {
        let at = self.at();
        let harness = self.m.chat.harness().id();
        let why = "Claude Code had no conversation to resume";
        let failure = Failure::new(FailureKind::NotStarted, why);
        let end = not_started(harness, &self.st.head, failure);
        self.give_back(&end);
        let text =
            "Claude Code could not resume its conversation, so the next prompt starts a new one";
        self.st.change(Change::Add(Add {
            id: format!("reset/{}", self.m.agent),
            data: Data::Notice(Notice {
                event: NoticeEvent::RESET,
                text: text.into(),
                at,
                ..Notice::default()
            }),
        }));
        self.st.forget_agent_session();
        self.refused = true;
    }
}

fn run_end_name(by: RunEnd) -> &'static str {
    match by {
        RunEnd::Idle => "idle",
        RunEnd::Result => "result",
        RunEnd::Ceiling => "ceiling",
        RunEnd::Exit => "exit",
    }
}

impl Port for Fx<'_> {
    fn step(&mut self) -> &mut Step {
        self.st
    }

    async fn answer(&mut self, request: &RawJson, decision: Decision) {
        let ask: HeldAsk = match gojson::parse(request.text().as_bytes()) {
            Ok(ask) => ask,
            Err(err) => return self.fail(err.into()),
        };
        let deny = |text: String, interrupt: Option<bool>| PermissionResult {
            behavior: PERMISSION_DENY.into(),
            message: Some(text),
            interrupt,
            ..PermissionResult::default()
        };
        let result = match decision {
            Decision::AllowOnce => PermissionResult {
                behavior: PERMISSION_ALLOW.into(),
                updated_input: claudesdk::raw(ask.input.text()),
                ..PermissionResult::default()
            },
            Decision::Refused(text) => deny(text, None),
            Decision::Cancelled(text) => deny(text, Some(true)),
        };
        self.answers.push(claudesdk::Answer {
            id: ask.id,
            result: Some(to_raw(&result)),
            ..claudesdk::Answer::default()
        });
    }

    async fn show(&mut self, id: &str, approval: Approval) {
        let chat = self.m.chat.clone();
        let mut call = match self.m.tail.call(&chat, id).await {
            Ok(Some(call)) => call,
            Ok(None) => return,
            Err(err) => return self.fail(err),
        };
        call.approval = Some(approval);
        self.st.change(Change::Set {
            id: id.into(),
            data: Data::Call(Box::new(call.clone())),
        });
        self.m.tail.put_call(id, call);
    }
}

fn parse_mode_ref(reference: &str) -> Option<(i64, &str, &str)> {
    let rest = reference.strip_prefix(&format!("{MODE_REF}/"))?;
    let (_, rest) = rest.split_once('/')?;
    let (g, rest) = rest.split_once('/')?;
    let (chat_mode, mode) = rest.split_once('/')?;
    Some((g.parse().ok()?, chat_mode, mode))
}
