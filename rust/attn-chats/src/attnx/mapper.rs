use std::future::ready;
use std::sync::Arc;

use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_harness::chatlog::{
    Add, CallStatus, Change, Data, End, Entry, Failure, FailureKind, Input, InputChange, Notice,
    NoticeEvent, SessionRef, SlashCommand,
};
use attn_harness::harness::{BotTold, Voice};
use attn_rt::{CancelCtx, gojson, golang, pausepoint};
use futures_util::future::BoxFuture;

use super::Attnx;
use super::keys::{GO, Provider};
use super::state::{Config, Offered, Saved, Sending, Steering};
use super::wire::{Command, Message, Mode, ModelRef, PROTOCOL_VERSION, Skill};
use crate::chat::{
    self, Asked, Chat, Compaction, Convergence, Drift, Exit, Got, PumpOptions, Pumping,
    ReconcilePlan, Spawn, Spawning, Step, Tail, TailOptions, Turn, Watching, given_back, is_open,
    not_started,
    pump, unsent,
};
use crate::{approval, points};

/// How often in a row attn starts an attnx again that ends in the middle of a run and stores nothing. Receipt: attnx itself
/// gives a model call up after 4 starts (RETRIES in attnx-agent/src/generation.rs) and never starts a command twice, so
/// only an attnx that cannot work gets this far. The recorded plays get to 2. Nothing waits between two starts, so this
/// number is all that ends them.
const MAX_CUT: i64 = 10;

const TOO_OLD: &str =
    "this attnx is too old for a chat that went back to an earlier message, so it needs an update";

const QUEUED: &str = "queued";
const UNANSWERED: &str = "unanswered";
const KIND_SKILL: &str = "skill";

pub(super) struct Mapper {
    pub(super) chat: Arc<Chat>,
    pub(super) attnx: Arc<Attnx>,
    journal: String,
    /// The state that the last step left.
    cached: Option<Saved>,
    pub(super) tail: Tail,
    pub(super) turn: Turn,
    /// Whether no end of a run follows the newest compaction in the log.
    pub(super) compacting: bool,
}

struct Watch<'a> {
    session: &'a str,
    compacting: &'a mut bool,
}

impl Watching for Watch<'_> {
    fn observed(&mut self, entry: &Entry, _: bool, _: &mut Turn) {
        if matches!(&*entry.data, Data::End(_)) {
            *self.compacting = false;
        } else if Compaction::recover(self.session, entry).is_some() {
            *self.compacting = true;
        }
    }
}

impl Mapper {
    pub(super) fn new(chat: Arc<Chat>, attnx: Arc<Attnx>) -> Mapper {
        Mapper {
            chat,
            attnx,
            journal: String::new(),
            cached: None,
            tail: Tail::default(),
            turn: Turn::default(),
            compacting: false,
        }
    }

    async fn read(&mut self, st: &mut Step) -> Result<(), Error> {
        let ctx = self.chat.host().life().ctx().clone();
        let saved = self.state(&st.head.journal.host).await?;
        self.sync(&saved.session, st.head.position).await?;
        self.turn.cancelled = self.turn.open && saved.stopping;
        let mut fx = Fx {
            config: Config::at(&st.head),
            stored: st.stored.clone(),
            s: saved,
            got_at: 0,
            end: 0,
            exit: None,
            failure: None,
            m: self,
            st,
        };
        for got in std::mem::take(&mut fx.st.got) {
            (fx.got_at, fx.end) = (got.at, got.end);
            match got.what {
                Got::Exited(exit) => fx.exited(exit).await,
                Got::Line { unterminated, .. } if unterminated => {}
                Got::Line { text, .. } => fx.line(&text).await,
            }
        }
        (fx.got_at, fx.end) = (0, 0);
        let is_ready = fx.exit.is_none() && fx.s.opened && !fx.s.refused;
        if is_ready && !fx.s.session.is_empty() && !fx.config.stop_on_open {
            approval::answer(&mut fx).await;
            fx.configure().await?;
            fx.pump(&ctx).await?;
            fx.ask_beside().await;
        }
        if let Some(err) = fx.failure.take() {
            return Err(err);
        }
        let is_ready = fx.exit.is_none() && fx.s.opened && !fx.s.refused;
        let rests = !fx.m.turn.open && fx.stored.is_empty() && fx.s.background.is_empty();
        fx.st.idle(is_ready && rests);
        fx.st.set_background(fx.s.background.clone());
        let (open, exited) = (fx.m.turn.open, fx.exit.is_some());
        let turn = &mut fx.m.turn;
        turn.report_activity(fx.st, open, exited, false, &fx.stored)
            .await;
        let runs = fx.exit.is_none() && !fx.s.refused;
        let asked = match runs {
            true if !fx.s.opened => Some(Asked::to_open("open", "")),
            true if fx.m.turn.open && fx.s.stopping => Some(Asked::new("stop", "")),
            _ => None,
        };
        fx.st.has_asked(asked);
        fx.st.compacting(is_open(fx.m.tail.compaction()));
        fx.save()
    }

    async fn state(&mut self, journal: &str) -> Result<Saved, Error> {
        if let Some(cached) = self.cached.as_ref().filter(|_| self.journal == journal) {
            return Ok(cached.clone());
        }
        let raw = self.chat.log().state().await?;
        self.journal = journal.into();
        Saved::decode(&raw)
    }

    async fn sync(&mut self, session: &str, position: i64) -> Result<(), Error> {
        let opts = TailOptions {
            open_on_output: true,
            track_all_calls: true,
            load_running_calls: true,
        };
        let mut watch = Watch {
            session,
            compacting: &mut self.compacting,
        };
        let (chat, turn) = (&self.chat, &mut self.turn);
        let synced = self
            .tail
            .sync(chat, session, position, turn, opts, &mut watch)
            .await;
        self.reopen_asked_compaction();
        synced
    }

    async fn is_working(&mut self) -> Result<bool, Error> {
        let head = self.chat.log().head().await?;
        self.sync(&head.agent_session, 0).await?;
        Ok(self.turn.open)
    }
}

impl chat::Mapper for Mapper {
    fn spawn<'a>(
        &'a mut self,
        ctx: &'a CancelCtx,
        spawning: Spawning,
    ) -> BoxFuture<'a, Result<Spawn, Error>> {
        Box::pin(self.start(ctx, spawning))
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

    /// attnx keeps the turns that leave in the same file, as a conversation that the chat's config names.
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

    fn offered(&self, _: &str) -> chat::Offered {
        let models = self
            .attnx
            .connections
            .read()
            .map(|catalog| catalog.models.iter().map(|m| m.id.clone()).collect());
        chat::Offered {
            current: String::new(),
            models,
        }
    }
}

/// One step of the chat, with what it sends and changes.
pub(super) struct Fx<'a> {
    pub(super) m: &'a mut Mapper,
    pub(super) st: &'a mut Step,
    pub(super) s: Saved,
    pub(super) config: Config,
    pub(super) stored: Vec<Input>,
    /// The time and the end in the journal of the line that is read, and zeros past the last.
    got_at: i64,
    pub(super) end: i64,
    exit: Option<Exit>,
    failure: Option<Error>,
}

impl Fx<'_> {
    pub(super) fn fail(&mut self, err: Error) {
        self.failure.get_or_insert(err);
    }

    pub(super) fn at(&self) -> i64 {
        match self.got_at {
            0 => self.st.now(),
            at => at,
        }
    }

    fn save(self) -> Result<(), Error> {
        let state = self.s.encode()?;
        let before = self.m.cached.as_ref().and_then(|saved| saved.encode().ok());
        if before.as_ref() != Some(&state) {
            self.st.set_state(state);
        }
        self.m.cached = Some(self.s);
        let config = golang::json(&self.config)?;
        if config != self.st.head.agent_config {
            self.st.set_agent_config(config);
        }
        Ok(())
    }

    pub(super) fn send(&mut self, command: &Command) {
        self.st.send(command.encode());
    }

    async fn submit(&mut self, sending: Sending) -> Result<(), Error> {
        let line = self.m.submission(&sending).await?;
        self.st.send(line);
        self.s.sending.push(sending);
        Ok(())
    }

    async fn line(&mut self, line: &[u8]) {
        let message: Message = match gojson::parse(line) {
            Ok(message) => message,
            Err(err) => {
                let line = format!("attnx wrote a line attn cannot read: {err}");
                return self.m.chat.logf(&line);
            }
        };
        if self.s.refused && !self.s.opened {
            return;
        }
        if self.config.stop_on_open {
            match &message.kind[..] {
                "item" | "text" | "answer" => return,
                "status" => {
                    self.config.stop_on_open = message.working;
                    return;
                }
                _ => {}
            }
        }
        match &message.kind[..] {
            "problem" => self.problem(message),
            "opened" => self.opened(message).await,
            "skills" => self.skills(message.skills),
            "lost" => self.lost(message).await,
            "refused" if self.s.opened => {
                let line = format!("attnx refused a command: {}", message.why);
                self.m.chat.logf(&line);
            }
            "refused" => self.refuse(FailureKind::Unknown, message.why).await,
            "item" => self.item(&message.id, message.item).await,
            "text" => self.text(&message.id, message.at, &message.text).await,
            "answer" => self.answer_holds(message.answer, message.texts),
            "position" => (self.config.after, self.s.cut) = (message.after, 0),
            "status" => self.status(message).await,
            "background" => self.background(&message.calls).await,
            "submission" => self.submitted(&message),
            "beside" => self.answered_beside(message),
            "event" if message.event.event == "modelCalled" => {
                let call = message.event.model_call();
                if self.m.turn.open && call.provider == GO && call.payer == Some("balance") {
                    self.s.balance_paid += call.cost.unwrap_or_default();
                }
                self.st.model_called(self.at(), call);
            }
            _ => {}
        }
    }

    fn problem(&mut self, message: Message) {
        let Message { server, why, .. } = message;
        let text = format!("attnx has a problem with the MCP server {server}: {why}");
        let shown = self.config.shown_problems.entry(server).or_default();
        if shown.insert(why) {
            let id = format!("problem/{}/{}", self.st.agent.id, self.end);
            let said = Notice {
                text,
                ..Notice::default()
            };
            self.note(id, said);
        }
    }

    fn skills(&mut self, skills: Vec<Skill>) {
        let commands = skills
            .into_iter()
            .filter_map(|skill| {
                let name = skill.name.trim().trim_start_matches('/').trim();
                (!name.is_empty()).then(|| SlashCommand {
                    name: name.into(),
                    kind: KIND_SKILL.into(),
                    description: skill.description.trim().into(),
                    hint: String::new(),
                })
            })
            .collect();
        let id = format!("cmds/{}/{}", self.st.agent.id, self.end);
        let harness = self.m.attnx.def.id();
        let at = self.at();
        self.m.tail.set_commands(self.st, id, harness, commands, at);
    }

    fn note(&mut self, id: String, said: Notice) {
        let at = self.at();
        self.st.change(Change::Add(Add {
            id,
            data: Data::Notice(Notice {
                event: NoticeEvent::INFO,
                at,
                ..said
            }),
        }));
    }

    async fn opened(&mut self, message: Message) {
        let speaks = message.protocol;
        if speaks != PROTOCOL_VERSION {
            let reason =
                format!("this attnx speaks protocol {speaks}, and attn speaks {PROTOCOL_VERSION}");
            return self.refuse(FailureKind::AttnFailed, reason).await;
        }
        let needs_conversations = self.config.needs_conversations(&self.st.head);
        if needs_conversations && message.conversation == 0 {
            return self.refuse(FailureKind::AttnFailed, TOO_OLD.into()).await;
        }
        self.s.opened = true;
        self.config.stop_on_open |= std::mem::take(&mut self.s.given_up);
        self.st.set_agent_session(&self.s.session);
        self.config.conversation = message.conversation;
        if needs_conversations {
            let again = self.m.sent_again(&self.s, &self.config).await;
            for line in again.unwrap_or_else(|err| {
                self.fail(err);
                Vec::new()
            }) {
                self.st.send(line);
            }
        }
        let models = message.models.iter().map(|offer| Offered {
            id: offer.model().to_string(),
            window: offer.window,
        });
        self.config.models = models.collect();
    }

    async fn configure(&mut self) -> Result<(), Error> {
        let (mut want, has) = (self.st.desired.clone(), self.st.applied.clone());
        let def = &self.m.attnx.def;
        if self.st.switching() || want.harness != *def.id() || want.model.is_unknown() {
            return Ok(());
        }
        let model_waits = self.starts_again_for_a_key();
        if model_waits {
            want.model = LaunchModel::recorded(&has.model);
            want.effort.clone_from(&has.effort);
        }
        let mode = def.modes.get(self.st.permission_mode()).copied();
        if want.model.id() == has.model
            && want.effort == has.effort
            && want.instructions_version == has.instructions_version
            && mode.unwrap_or_default() == has.agent_mode
        {
            return Ok(());
        }
        let tools = self.m.chat.tools().await;
        let same_tools = want.tools_hash == has.tools_hash;
        let (setup, mut applied) = self.m.setup(&want, &tools, &self.s.dir, has).await?;
        if !model_waits && same_tools {
            applied.desired_gen = self.st.head.desired_gen;
        }
        self.st.set_applied(applied);
        self.send(&Command::Configure { setup });
        Ok(())
    }

    fn starts_again_for_a_key(&self) -> bool {
        self.s.background.is_empty()
            && Provider::of(self.st.desired.model.id()).is_some_and(|of| {
                !self.s.keys.iter().any(|key| key == of.id)
                    || !self
                        .m
                        .attnx
                        .connections
                        .current_for(of.id, self.st.agent.credentials)
            })
    }

    async fn starts_again_for_a_release(&self) -> bool {
        let kept = self.m.attnx.program.kept().await;
        !kept.is_empty() && kept != self.s.release && self.s.background.is_empty()
    }

    async fn status(&mut self, message: Message) {
        self.s.running = message.working;
        if let Some(retry) = message.retry
            && !self.s.retried
        {
            self.s.retried = true;
            let id = format!("retry/{}/{}", self.st.agent.id, self.end);
            let said = Notice {
                text: format!("Asking the model again: {}", retry.error),
                own_work: true,
                ..Notice::default()
            };
            self.note(id, said);
        }
        if message.working {
            self.began_itself();
        } else if !self.st.ending() {
            self.withdraw_steers();
        }
    }

    /// Takes back the words that the run ended without, so that they start the next one.
    fn withdraw_steers(&mut self) {
        for steered in self.s.steering.clone() {
            let request = steered.request;
            self.send(&Command::Withdraw { request });
        }
    }

    fn submitted(&mut self, message: &Message) {
        let request = &message.request;
        if message.status == QUEUED {
            let sent = self.s.sending.iter_mut();
            let of_request = sent.filter(|sending| sending.request == *request);
            of_request.for_each(|sending| sending.taken = true);
            return;
        }
        self.placed(request);
        if message.status == UNANSWERED && message.entry == 0 {
            let steering = &mut self.s.steering;
            steering.retain(|steered| steered.request != *request);
        }
    }

    fn placed(&mut self, request: &str) {
        let sending = &mut self.s.sending;
        sending.retain(|sending| sending.request != request);
    }

    /// Notes that attnx stored the request, with each input that it carried into the run.
    pub(super) async fn read(&mut self, request: &str) {
        self.placed(request);
        let steering = std::mem::take(&mut self.s.steering).into_iter();
        let (carried, others): (Vec<Steering>, Vec<Steering>) =
            steering.partition(|steered| steered.request == request);
        self.s.steering = others;
        let Some(prompt) = carried.first().map(|first| first.input.clone()) else {
            return;
        };
        let at = self.at();
        for part in carried {
            let stored = self.stored.iter().find(|stored| stored.id == part.input);
            if let Some(input) = stored.cloned() {
                let (turn, told) = (&mut self.m.turn, BotTold::default());
                turn.take(self.st, &mut self.stored, &input, &prompt, told, at)
                    .await;
            }
        }
    }

    async fn exited(&mut self, exit: Exit) {
        self.exit = Some(exit.clone());
        let interrupted = self.s.background.clone();
        for task in &interrupted {
            self.command_ended(&task.id, CallStatus::INTERRUPTED).await;
        }
        self.s.background.clear();
        if self.st.ending() {
            approval::drop_all(self).await;
            if self.m.turn.open && self.st.switching() {
                self.config.stop_on_open = true;
                let end = End::cut_short("", self.m.tail.unreturned(&self.s.session));
                self.end_run(format!("end/{}", self.st.agent.id), end);
            } else {
                self.s.stopping = self.m.turn.open;
            }
            return;
        }
        if self.s.refused {
            return;
        }
        let reason = match () {
            () if exit.host_gone => "the harness host is gone".into(),
            () if exit.stderr.is_empty() => format!("attnx ended with {}", exit.code),
            () => exit.stderr,
        };
        let unsent = self.s.sending.iter().any(|sending| !sending.taken);
        let left = self.m.turn.open || unsent || !self.stored.is_empty() || !interrupted.is_empty();
        if left || !self.s.opened {
            let line = format!("agent {} exited: {reason}", self.st.agent.id);
            self.m.chat.logf(&line);
        }
        if !left {
            return;
        }
        if !self.s.opened && !exit.host_gone {
            return self.refuse(FailureKind::NotStarted, reason).await;
        }
        self.s.cut += 1;
        if self.s.cut > MAX_CUT {
            return self.refuse(FailureKind::AgentExited, reason).await;
        }
        self.st.restart(true);
    }

    /// Gives the person their words back, as this agent cannot run the chat.
    async fn refuse(&mut self, kind: FailureKind, reason: String) {
        if self.s.refused {
            return;
        }
        self.s.refused = true;
        let failure = Failure::new(kind, &*reason);
        let refused = End {
            not_started: !self.s.opened,
            ..not_started(self.m.attnx.def.id(), &self.st.head, failure.clone())
        };
        let message = refused.why();
        let line = format!("the agent cannot run this chat: {reason}");
        self.m.chat.logf(&line);
        approval::drop_all(self).await;
        if self.m.turn.open {
            let mut end = End {
                not_started: refused.not_started,
                failure: Some(failure),
                ..End::cut_short(reason, self.m.tail.unreturned(&self.s.session))
            };
            for sending in &self.s.sending {
                if sending.mode == Mode::FollowUp && !sending.taken {
                    end = refused.clone();
                    let request = sending.request.clone();
                    self.st.input(InputChange::MarkUnsent(request));
                }
            }
            if end.stop_reason == refused.stop_reason {
                let (inputs, entries) = given_back(&self.stored, &refused, self.at());
                self.gave_back(inputs, entries, &refused);
            }
            self.end_run(format!("end/{}", self.st.agent.id), end);
        }
        self.s.sending.clear();
        self.s.steering.clear();
        self.s.cut = 0;
        self.give_back(&refused);
        self.st.refuse_start(message);
        if self.exit.is_none() && !self.st.ending() {
            self.st.stop();
        }
    }

    fn give_back(&mut self, refused: &End) {
        let (inputs, entries) = unsent(&self.stored, refused, self.at());
        self.gave_back(inputs, entries, refused);
    }

    fn gave_back(&mut self, inputs: Vec<InputChange>, entries: Vec<Change>, refused: &End) {
        inputs.into_iter().for_each(|input| self.st.input(input));
        entries.into_iter().for_each(|entry| self.st.change(entry));
        self.refuse_compactions(&refused.why());
        self.m.turn.turned |= chat::has_work(&self.stored);
        self.stored.clear();
    }

    async fn lost(&mut self, message: Message) {
        if self.config.needs_conversations(&self.st.head) && message.conversation == 0 {
            return self.refuse(FailureKind::AttnFailed, TOO_OLD.into()).await;
        }
        pausepoint::at(points::ATTNX_SESSION_LOST).await;
        self.st.forget_agent_session();
        self.config = std::mem::take(&mut self.config).of_new_session();
        let at = self.at();
        self.st.change(Change::Add(Add {
            id: format!("reset/{}", self.st.agent.id),
            data: Data::Notice(Notice {
                event: NoticeEvent::RESET,
                text: "attnx could not find its session, so the next prompt starts a new one"
                    .into(),
                at,
                ..Notice::default()
            }),
        }));
        let why = "attnx had no session to resume".into();
        self.refuse(FailureKind::NotStarted, why).await;
    }

    pub(super) fn end_run(&mut self, id: String, mut end: End) {
        if let Some(runs) = ModelRef::of(&self.st.applied.model) {
            end.model = runs.model;
        }
        let end = self.settle_compaction(end);
        let paid = std::mem::take(&mut self.s.balance_paid);
        if paid > 0.0 {
            let amount = if paid < 0.01 {
                "<$0.01".into()
            } else {
                format!("${paid:.2}")
            };
            let note = Notice {
                text: format!(
                    "OpenCode paid this answer from your balance: {amount}. Go is at its limit, and Use balance is on in OpenCode Console."
                ),
                ..Notice::default()
            };
            self.note(format!("balance/{id}"), note);
        }
        let (harness, at) = (self.m.attnx.def.id(), self.at());
        self.m.turn.finish(self.st, id, end, at, harness, false);
        self.m.tail.forget_returned();
        (self.s.stopping, self.s.retried, self.s.answer) = (false, false, 0);
        self.s.said.clear();
    }

    async fn pump(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        if !self.m.turn.open
            && !self.st.switching()
            && !self.st.holds_back()
            && self.s.steering.is_empty()
            && let Some(input) = chat::next_input(&self.stored)
        {
            let attnx = &self.m.attnx;
            let voice = if input.from.is_some() {
                Voice::Attn
            } else {
                Voice::User
            };
            let reason = match attnx
                .connections
                .snapshot(attnx.offered_models(ctx, false))
                .await
            {
                Err(why) => Some(Failure::from_error(&why, FailureKind::NotStarted)),
                Ok(snapshot) => snapshot.refusal(
                    self.st.desired.model.id(),
                    chat::millis_of(attnx.host.clock().wall()) / 1000,
                    self.m.chat.sends_anyway(&input.id),
                    voice,
                ),
            };
            if let Some(why) = reason {
                let end = not_started(attnx.def.id(), &self.st.head, why);
                self.give_back(&end);
                return Ok(());
            }
        }
        let opts = PumpOptions {
            ready: true,
            active_turn: self.m.turn.open,
            can_send_while_open: false,
            steers: self.m.turn.compact.is_empty(),
            unanswered: self.s.steering_inputs(),
            stop_on_switch: true,
        };
        let mut stored = std::mem::take(&mut self.stored);
        let pumped = pump(self, ctx, &mut stored, opts).await;
        self.stored = stored;
        pumped
    }
}

impl Pumping for Fx<'_> {
    fn turn(&mut self) -> (&mut Turn, &mut Step) {
        (&mut self.m.turn, self.st)
    }

    async fn cancel_holds(&mut self) {
        approval::cancel(self).await;
    }

    async fn send_cancel(&mut self) -> Result<bool, Error> {
        self.s.stopping = true;
        self.send(&Command::Stop);
        Ok(true)
    }

    async fn steer(
        &mut self,
        _: &mut Vec<Input>,
        prompt: Input,
        parts: Vec<Input>,
    ) -> Result<(), Error> {
        let request = format!("{}/{}", prompt.id, self.st.head.position);
        self.s
            .steering
            .extend(parts.into_iter().map(|part| Steering {
                input: part.id,
                request: request.clone(),
            }));
        self.submit(Sending {
            request,
            text: prompt.text,
            pictures: prompt.pictures,
            mode: Mode::Steers,
            ..Sending::default()
        })
        .await
    }

    async fn reconcile(&mut self, drift: Drift, _: bool, _: bool) -> Result<ReconcilePlan, Error> {
        let starts_again = (drift.tools && self.s.background.is_empty())
            || self.starts_again_for_a_key()
            || self.starts_again_for_a_release().await;
        Ok(match starts_again {
            true => Convergence::RestartWhenIdle.into(),
            false => Convergence::Converged.into(),
        })
    }

    async fn send(
        &mut self,
        prompt: &Input,
        _: &ReconcilePlan,
        preface: &str,
    ) -> Result<(), Error> {
        let request = prompt.id.clone();
        if !prompt.compact.is_empty() {
            let (session, now) = (&self.s.session, self.st.now());
            let started = self.st.start_asked_compaction(session, prompt, 0, now);
            self.m.tail.set_compaction(Some(started));
            let compacts = Sending {
                request,
                compacts: true,
                ..Sending::default()
            };
            return self.submit(compacts).await;
        }
        let text = match preface.is_empty() {
            true => prompt.text.clone(),
            false => [preface, &prompt.text].join("\n\n"),
        };
        self.submit(Sending {
            request,
            text,
            pictures: prompt.pictures.clone(),
            mode: Mode::FollowUp,
            ..Sending::default()
        })
        .await
    }
}
