use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, CallStatus, Change, Data, End, Entry, Failure, FailureKind, Input, InputChange, Notice,
    NoticeEvent, Outcome, SlashCommand, given_back,
};
use attn_harness::harness::{BotTold, Voice};
use attn_rt::CancelCtx;

use super::Attnx;
use super::keys::{GO, Provider};
use super::state::{
    Offered, Sending, Steering, StreamConfig, StreamState, is_in_server, model_window,
};
use super::wire::{Command, Message, Mode, ModelRef, Part, Skill};
use crate::approval;
use crate::chat::{
    self, Block, Chat, Compaction, Convergence, Drift, PumpOptions, Pumping, ReconcilePlan, Step,
    Tail, TailOptions, Turn, Watching, blocks, is_open, not_started, pump, unsent,
};

const QUEUED: &str = "queued";
const UNANSWERED: &str = "unanswered";

pub(super) struct Stream {
    pub(super) chat: Arc<Chat>,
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

impl Stream {
    pub(super) fn new(chat: Arc<Chat>) -> Stream {
        Stream {
            chat,
            tail: Tail::default(),
            turn: Turn::default(),
            compacting: false,
        }
    }

    pub(super) async fn sync(&mut self, session: &str, position: i64) -> Result<(), Error> {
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

    pub(super) fn is_stopping(&self, state: &StreamState) -> bool {
        self.turn.open && state.stopping
    }

    pub(super) fn sync_stopping(&mut self, state: &StreamState) {
        self.turn.cancelled = self.is_stopping(state);
    }

    pub(super) async fn is_working(&mut self) -> Result<bool, Error> {
        let head = self.chat.log().head().await?;
        self.sync(&head.agent_session, 0).await?;
        Ok(self.turn.open)
    }

    /// The line that gives attnx the words, or that has it compact.
    pub(super) async fn submission(&self, sending: &Sending) -> Result<String, Error> {
        let request = sending.request.clone();
        if sending.compacts {
            return Ok(Command::Compact { request }.encode());
        }
        let blocks = blocks(self.chat.log(), &sending.text, &sending.pictures).await?;
        let parts = blocks.into_iter().map(|block| match block {
            Block::Text(text) => Part::Text { text },
            Block::Picture { media_type, data } => Part::Image {
                data,
                mime_type: media_type,
            },
        });
        let mut content: Vec<Part> = parts.collect();
        if content.is_empty() {
            content.push(Part::Text {
                text: String::new(),
            });
        }
        let mode = sending.mode;
        let submit = Command::Submit {
            request,
            content,
            mode,
        };
        Ok(submit.encode())
    }

    pub(super) async fn stored_ids(&self) -> Result<Vec<String>, Error> {
        Ok(self
            .chat
            .log()
            .stored()
            .await?
            .into_iter()
            .map(|input| input.id)
            .collect())
    }

    /// What the agent before this one was given and may not have stored.
    pub(super) async fn sent_again(
        &self,
        state: &StreamState,
        config: &StreamConfig,
    ) -> Result<Vec<String>, Error> {
        let mut dropped = Vec::new();
        if !state.steering.is_empty() {
            let stored_ids = self.stored_ids().await?;
            for steered in &state.steering {
                if !stored_ids.iter().any(|id| id == &steered.input) {
                    dropped.push(steered.request.as_str());
                }
            }
        }
        let mut out = Vec::new();
        for again in &state.sending {
            if dropped.contains(&again.request.as_str()) {
                continue;
            }
            out.push(self.submission(again).await?);
        }
        if state.stopping || config.stop_on_open {
            out.push(Command::Stop.encode());
        }
        Ok(out)
    }
}

pub(super) struct StreamContext<'a> {
    pub(super) attnx: &'a Arc<Attnx>,
    pub(super) session: &'a str,
    pub(super) models: &'a [Offered],
    pub(super) keys: &'a [String],
    pub(super) release: &'a str,
    pub(super) opened: bool,
}

pub(super) struct StreamStep<'a> {
    pub(super) stream: &'a mut Stream,
    pub(super) st: &'a mut Step,
    pub(super) state: &'a mut StreamState,
    pub(super) config: &'a mut StreamConfig,
    pub(super) stored: &'a mut Vec<Input>,
    pub(super) failure: &'a mut Option<Error>,
    pub(super) ctx: StreamContext<'a>,
    pub(super) got_at: i64,
    pub(super) end: i64,
}

impl StreamStep<'_> {
    pub(super) fn fail(&mut self, err: Error) {
        self.failure.get_or_insert(err);
    }

    pub(super) fn at(&self) -> i64 {
        match self.got_at {
            0 => self.st.now(),
            at => at,
        }
    }

    pub(super) fn is_in_server(&self) -> bool {
        is_in_server(self.ctx.session)
    }

    pub(super) fn window(&self, model: &str) -> i64 {
        model_window(self.ctx.models, model)
    }

    pub(super) fn send(&mut self, command: &Command) {
        self.st.send(command.encode());
    }

    async fn submit(&mut self, sending: Sending) -> Result<(), Error> {
        let line = self.stream.submission(&sending).await?;
        self.st.send(line);
        self.state.sending.push(sending);
        Ok(())
    }

    pub(super) fn note(&mut self, id: String, said: Notice) {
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

    pub(super) async fn reduce(&mut self, message: Message) -> bool {
        if self.config.stop_on_open {
            match &message.kind[..] {
                "item" | "text" | "answer" => return false,
                "status" => {
                    self.config.stop_on_open = message.working;
                    return false;
                }
                _ => {}
            }
        }
        match &message.kind[..] {
            "skills" => self.skills(message.skills),
            "item" => self.item(&message.id, message.item).await,
            "text" => self.text(&message.id, message.at, &message.text).await,
            "answer" => self.answer_holds(message.answer, message.texts),
            "position" => {
                self.config.after = message.after;
                return true;
            }
            "status" => self.status(message).await,
            "background" => self.background(&message.calls).await,
            "submission" => self.submitted(&message),
            "beside" => self.answered_beside(message),
            "event" if message.entry != 0 && message.entry <= self.config.usage => {}
            "event" if message.event.event == "modelCalled" => {
                self.config.usage = self.config.usage.max(message.entry);
                let call = message.event.model_call();
                if self.stream.turn.open && call.provider == GO && call.payer == Some("balance") {
                    self.state.balance_paid += call.cost.unwrap_or_default();
                }
                self.st.model_called(self.at(), call);
            }
            _ => {}
        }
        false
    }

    pub(super) async fn opened(&mut self, conversation: i64, replay: bool) {
        self.config.stop_on_open |= std::mem::take(&mut self.state.given_up);
        self.st.set_agent_session(self.ctx.session);
        let is_new = self.config.conversation == 0;
        if is_new && self.is_in_server() && self.stream.turn.open && self.state.sending.is_empty() {
            let why = "Attnx started a new session for this chat.";
            let end = End::cut_short(why, self.stream.tail.unreturned(self.ctx.session));
            self.end_run(format!("end/{}", self.st.agent.id), end);
        }
        self.config.conversation = conversation;
        if replay {
            let again = self.stream.sent_again(self.state, self.config).await;
            for line in again.unwrap_or_else(|err| {
                self.fail(err);
                Vec::new()
            }) {
                self.st.send(line);
            }
        }
    }

    fn skills(&mut self, skills: Vec<Skill>) {
        let commands = skills
            .into_iter()
            .filter_map(|skill| {
                let name = skill.name.trim().trim_start_matches('/').trim();
                (!name.is_empty()).then(|| SlashCommand {
                    name: name.into(),
                    kind: attn_protocol::ChatSlashCommandKind::Skill,
                    description: skill.description.trim().into(),
                    hint: String::new(),
                })
            })
            .collect();
        let id = format!("cmds/{}/{}", self.st.agent.id, self.end);
        let harness = self.ctx.attnx.def.id();
        let at = self.at();
        self.stream
            .tail
            .set_commands(self.st, id, harness, commands, at);
    }

    async fn status(&mut self, message: Message) {
        self.state.running = message.working;
        if let Some(retry) = message.retry
            && !self.state.retried
        {
            self.state.retried = true;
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
        } else {
            self.withdraw_steers();
            if self.state.heard {
                let end = End {
                    outcome: Outcome::NO_REPLY,
                    ..End::default()
                };
                self.end_run(format!("end/{}/{}", self.st.agent.id, self.end), end);
            }
        }
    }

    /// Takes back the words that the run ended without, so that they start the next one.
    fn withdraw_steers(&mut self) {
        for steered in self.state.steering.clone() {
            let request = steered.request;
            self.send(&Command::Withdraw { request });
        }
    }

    fn submitted(&mut self, message: &Message) {
        let request = &message.request;
        if message.status == QUEUED {
            let sent = self.state.sending.iter_mut();
            let of_request = sent.filter(|sending| sending.request == *request);
            of_request.for_each(|sending| sending.taken = true);
            return;
        }
        self.placed(request);
        if message.status == UNANSWERED && message.entry == 0 && !self.drop_steer(request) {
            self.never_began(message);
        }
    }

    /// Leaves the words of the request to the next run. False when it carried none into this one.
    pub(super) fn drop_steer(&mut self, request: &str) -> bool {
        self.placed(request);
        let before = self.state.steering.len();
        let steering = &mut self.state.steering;
        steering.retain(|steered| steered.request != request);
        steering.len() < before
    }

    /// Ends the run of words that the server stopped before it began with them, for which it names no end.
    fn never_began(&mut self, message: &Message) {
        let waits = self.state.running || !self.state.sending.is_empty();
        if !self.is_in_server() || !self.stream.turn.open || waits {
            return;
        }
        let end = match self.state.stopping {
            true => End {
                outcome: Outcome::INTERRUPTED,
                ..End::default()
            },
            false => End::cut_short(
                &*message.reason,
                self.stream.tail.unreturned(self.ctx.session),
            ),
        };
        self.end_run(format!("end/{}/{}", self.st.agent.id, self.end), end);
    }

    fn placed(&mut self, request: &str) {
        let sending = &mut self.state.sending;
        sending.retain(|sending| sending.request != request);
    }

    /// Notes that attnx stored the request, with each input that it carried into the run.
    pub(super) async fn read(&mut self, request: &str) {
        self.placed(request);
        let steering = std::mem::take(&mut self.state.steering).into_iter();
        let (carried, others): (Vec<Steering>, Vec<Steering>) =
            steering.partition(|steered| steered.request == request);
        self.state.steering = others;
        let Some(prompt) = carried.first().map(|first| first.input.clone()) else {
            return;
        };
        let at = self.at();
        for part in carried {
            if let Some(input) = self.st.stored_input(&part.input, self.stored).await {
                let (turn, told) = (&mut self.stream.turn, BotTold::default());
                turn.take(self.st, self.stored, &input, &prompt, told, at)
                    .await;
            }
        }
    }

    fn clear_steers_on_exit(&mut self) {
        if !self.state.steering.is_empty() {
            self.config.stop_on_open = true;
            for steered in std::mem::take(&mut self.state.steering) {
                self.placed(&steered.request);
            }
        }
    }

    pub(super) async fn exited(&mut self) -> bool {
        let interrupted = self.state.background.clone();
        for task in &interrupted {
            self.command_ended(&task.id, CallStatus::INTERRUPTED).await;
            self.offer(&task.id, Vec::new()).await;
        }
        self.state.background.clear();
        if self.st.ending() {
            approval::drop_all(self).await;
            self.clear_steers_on_exit();
            if self.stream.turn.open && self.st.switching() {
                self.config.stop_on_open = true;
                let end = End::cut_short("", self.stream.tail.unreturned(self.ctx.session));
                self.end_run(format!("end/{}", self.st.agent.id), end);
            } else {
                self.state.stopping = self.stream.turn.open;
            }
            return false;
        }
        if !self.stream.turn.open {
            self.clear_steers_on_exit();
        }
        let waiting_after_failure = self.st.head.waits_after_failure || self.st.holds_back();
        if waiting_after_failure && !self.stream.turn.open {
            approval::drop_all(self).await;
            return !self.st.holds_back() && !self.stored.is_empty();
        }
        self.stream.turn.open
            || self.state.has_unsent()
            || !self.stored.is_empty()
            || !interrupted.is_empty()
    }

    pub(super) async fn refuse(&mut self, kind: FailureKind, reason: String) {
        let failure = Failure::new(kind, &*reason);
        let refused = End {
            not_started: !self.ctx.opened,
            ..not_started(self.ctx.attnx.def.id(), &self.st.head, failure.clone())
        };
        let message = refused.why();
        let line = format!("the agent cannot run this chat: {reason}");
        self.stream.chat.logf(&line);
        approval::drop_all(self).await;
        if self.stream.turn.open {
            let mut end = End {
                not_started: refused.not_started,
                failure: Some(failure),
                ..End::cut_short(reason, self.stream.tail.unreturned(self.ctx.session))
            };
            for sending in &self.state.sending {
                if sending.mode == Mode::FollowUp && !sending.taken {
                    end = refused.clone();
                    let request = sending.request.clone();
                    self.st.input(InputChange::MarkUnsent(request));
                }
            }
            if end.stop_reason == refused.stop_reason {
                let (inputs, entries) = given_back(self.stored, &refused.why(), self.at());
                self.gave_back(inputs, entries, &refused);
            }
            self.end_run(format!("end/{}", self.st.agent.id), end);
        }
        self.state.clear_after_refusal();
        self.give_back(&refused);
        self.st.refuse_start(message);
    }

    fn give_back(&mut self, refused: &End) {
        let (inputs, entries) = unsent(self.stored, refused, self.at());
        self.gave_back(inputs, entries, refused);
    }

    fn gave_back(&mut self, inputs: Vec<InputChange>, entries: Vec<Change>, refused: &End) {
        inputs.into_iter().for_each(|input| self.st.input(input));
        entries.into_iter().for_each(|entry| self.st.change(entry));
        self.refuse_compactions(&refused.why());
        self.stream.turn.turned |= chat::has_work(self.stored);
        self.stored.clear();
    }

    pub(super) fn end_run(&mut self, id: String, mut end: End) {
        if let Some(runs) = ModelRef::of(&self.st.applied.model) {
            end.model = runs.model;
        }
        let end = self.settle_compaction(end);
        let paid = std::mem::take(&mut self.state.balance_paid);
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
        let (harness, at) = (self.ctx.attnx.def.id(), self.at());
        self.stream
            .turn
            .finish(self.st, id, end, at, harness, false);
        self.stream.tail.forget_returned();
        self.state.reset_for_run_end();
    }

    pub(super) fn starts_again_for_a_key(&self) -> bool {
        !self.is_in_server()
            && self.state.background.is_empty()
            && Provider::of(self.st.desired.model.id()).is_some_and(|of| {
                !self.ctx.keys.iter().any(|key| key == of.id)
                    || !self
                        .ctx
                        .attnx
                        .connections
                        .current_for(of.id, self.st.agent.credentials)
            })
    }

    async fn starts_again_for_a_release(&self) -> bool {
        let kept = self.ctx.attnx.program.kept().await;
        !self.is_in_server()
            && !kept.is_empty()
            && kept != self.ctx.release
            && self.state.background.is_empty()
    }

    pub(super) async fn pump(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        if !self.stream.turn.open
            && !self.st.switching()
            && !self.st.holds_back()
            && self.state.steering.is_empty()
            && let Some(input) = chat::next_input(self.stored)
        {
            let attnx = self.ctx.attnx;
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
                    self.stream.chat.sends_anyway(&input.id),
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
            active_turn: self.stream.turn.open,
            can_send_while_open: false,
            steers: self.stream.turn.compact.is_empty(),
            unanswered: self.state.steering_inputs(),
            stop_on_switch: true,
        };
        let mut stored = std::mem::take(self.stored);
        let pumped = pump(self, ctx, &mut stored, opts).await;
        *self.stored = stored;
        pumped
    }

    pub(super) async fn finish(self, is_ready: bool, exited: bool) {
        if !exited && self.stream.turn.can_open(self.st) {
            self.st.hold_inputs(self.state.steering_inputs());
        }
        let rests =
            !self.stream.turn.open && self.stored.is_empty() && self.state.background.is_empty();
        self.st.idle(is_ready && rests);
        self.st.set_background(self.state.background.clone());
        let open = self.stream.turn.open;
        let turn = &mut self.stream.turn;
        turn.report_activity(self.st, open, exited, false, self.stored)
            .await;
        self.st.compacting(is_open(self.stream.tail.compaction()));
    }
}

impl Pumping for StreamStep<'_> {
    fn turn(&mut self) -> (&mut Turn, &mut Step) {
        (&mut self.stream.turn, self.st)
    }

    async fn cancel_holds(&mut self) {
        approval::cancel(self).await;
    }

    async fn send_cancel(&mut self) -> Result<bool, Error> {
        self.state.stopping = true;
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
        self.state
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
        let has_other_tools = drift.tools && !self.is_in_server();
        let starts_again = (has_other_tools && self.state.background.is_empty())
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
            let (session, now) = (self.ctx.session, self.st.now());
            let started = self.st.start_asked_compaction(session, prompt, 0, now);
            self.stream.tail.set_compaction(Some(started));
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
