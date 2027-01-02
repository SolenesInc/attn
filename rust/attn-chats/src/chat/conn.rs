use std::sync::Arc;

use attn_adapters::chatdef::Protocol;
use attn_foundation::crashpoint;
use attn_foundation::launchmodel::LaunchModel;
use attn_harness::chatlog::{
    self, Add, Applied, Author, BackgroundTask, Batch, CallAct, Change, CompactTrigger, Conflict,
    Data, Desired, Ending, Head, Hold, Input, InputChange, InputState, MAX_BATCH_LINES, Mark, Next,
    Outcome, Place, SessionRef, SettleModel, Still, TaskStep, Wait, is_storage_failure,
};
use attn_harness::harness::{self, CompactionResult, ModelCall, TurnUse};
use attn_harness::{Error, cause};
use attn_rt::{CancelCtx, clock, pausepoint};
use attn_transcript::sessioncost::Observation;
use futures_util::future::BoxFuture;

use super::beside::Question;
use super::deadlines::{Due, Waited};
use super::spent::spent_beside;
use super::transport::{LiveAgent, TransportEvent, TransportLine, TransportRead, Written};
use super::{Acted, Chat, at_millis, millis_of};
use crate::points;

/// Identity and credential generation of the agent that a step runs for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub(crate) credentials: Option<u64>,
}

/// Turns what an agent writes into its chat's entries, and what the chat holds for the agent into lines to it.
pub trait Mapper: Send + Sync {
    fn spawn<'a>(
        &'a mut self,
        ctx: &'a CancelCtx,
        spawning: Spawning,
    ) -> BoxFuture<'a, Result<Spawn, Error>>;

    /// Reads what the agent wrote and what the chat holds, and says in the step what follows. Only its commit keeps that.
    fn step<'a>(&'a mut self, st: &'a mut Step) -> BoxFuture<'a, Result<(), Error>>;

    fn working<'a>(&'a mut self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<bool, Error>>;

    /// Whether the running turn takes more words now.
    fn steers<'a>(&'a mut self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<bool, Error>>;

    fn offered(&self, agent_config: &str) -> Offered;

    /// The tokens at which the agent said that it compacts itself on that model. None when it did not say.
    fn compacts_at(&self, _agent_config: &str, _model: &str) -> Option<i64> {
        None
    }

    /// Whether the agent, by what it reports, runs the model of that id.
    fn runs_model(&self, reported: &str, id: &str) -> bool {
        reported == id
    }

    /// Keeps the session as it is now, safe from a cut. None where going back is final.
    fn keep<'a>(
        &'a mut self,
        _ctx: &'a CancelCtx,
        _session: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionRef>, Error>> {
        Box::pin(async { Err(NotSupported.into()) })
    }

    /// Gives what the chat opens next: the session with nothing after the mark. Cutting twice changes nothing. `again` says
    /// that a daemon before this one may have cut it already.
    fn cut<'a>(
        &'a mut self,
        _ctx: &'a CancelCtx,
        _session: &'a str,
        _at: &'a str,
        _again: bool,
    ) -> BoxFuture<'a, Result<SessionRef, Error>> {
        Box::pin(async { Err(NotSupported.into()) })
    }

    /// Does that with one call that the agent said it can be done with, and answers once the agent has.
    fn act_on_call<'a>(
        &'a mut self,
        _ctx: &'a CancelCtx,
        _request: &'a str,
        _call: &'a str,
        _act: CallAct,
    ) -> BoxFuture<'a, Result<Acted, Error>> {
        Box::pin(async { Err(NotSupported.into()) })
    }

    /// Makes the turns that `keep` put elsewhere the session again, and gives what the chat opens next. `again` is as in
    /// `cut`.
    fn restore<'a>(
        &'a mut self,
        _ctx: &'a CancelCtx,
        kept: SessionRef,
        _again: bool,
    ) -> BoxFuture<'a, Result<SessionRef, Error>> {
        Box::pin(async { Ok(kept) })
    }
}

/// The harness has no way to do what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotSupported;

impl std::fmt::Display for NotSupported {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("not supported")
    }
}

impl std::error::Error for NotSupported {}

/// The model an agent runs, and those it offers when it says so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offered {
    pub current: String,
    pub models: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct Spawning {
    pub dir: String,
    pub agent: String,
    pub desired: Desired,
    pub desired_gen: i64,
    pub applied: Applied,
    /// Whether the agent runs in a server that other chats use too, and not as a process of its own.
    pub in_server: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Spawn {
    pub argv: Vec<String>,
    pub env: Vec<String>,
    pub dir: String,
    pub out: Vec<String>,
    pub state: Option<Vec<u8>>,
    pub applied: Option<Applied>,
    /// The session that the agent cannot go on in. The next prompt tells it the chat instead.
    pub lost_session: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub working: bool,
    pub turned: bool,
}

/// What came from the agent, by the place in its journal where that ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub end: i64,
    pub at: i64,
    pub what: Got,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Got {
    Line { text: Vec<u8>, unterminated: bool },
    Exited(Exit),
}

impl Received {
    pub fn exited(&self) -> Option<&Exit> {
        match &self.what {
            Got::Exited(exit) => Some(exit),
            Got::Line { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exit {
    pub code: i64,
    pub host_gone: bool,
    pub stderr: String,
    /// The newest line to the agent that it read.
    pub read: i64,
}

/// What an agent has to do soon, and for which request among those of the same name.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Asked {
    what: String,
    request: String,
    opens: bool,
}

impl Asked {
    pub fn new(what: &str, request: impl ToString) -> Asked {
        Asked {
            what: format!("answer {what}"),
            request: request.to_string(),
            opens: false,
        }
    }

    /// An agent that was told to stop a run has to end it. That it heard so is not enough.
    pub fn to_stop(run: impl ToString) -> Asked {
        Asked {
            what: "stop".into(),
            request: run.to_string(),
            opens: false,
        }
    }

    /// What an agent has to answer before its session is open, which can wait for the user's own MCP servers.
    pub fn to_open(what: &str, request: impl ToString) -> Asked {
        Asked {
            opens: true,
            ..Asked::new(what, request)
        }
    }
}

/// One step of a chat: what its log holds, what its agent wrote since, and what the mapper makes of both.
pub struct Step {
    pub head: Head,
    pub desired: Desired,
    pub applied: Applied,
    pub agent: Agent,
    pub stored: Vec<Input>,
    pub waiting: Vec<Wait>,
    pub held: Vec<Hold>,
    pub got: Vec<Received>,

    pub(super) chat: Arc<Chat>,
    pub(super) going_back: bool,
    /// Read only when an input that attn sent waits.
    pub(super) in_bot_chat: bool,
    pub(super) batch: Batch,
    answered: Vec<i64>,
    wake: i64,
    stopping: u64,
    activity: Option<Activity>,
    idle: Option<bool>,
    awaits: Option<Asked>,
    compacting: Option<bool>,
    compacted: Vec<harness::Compaction>,
    model_calls: Vec<(i64, ModelCall)>,
    start_refusal: String,
    asked: Option<String>,
    answered_beside: Vec<(String, Result<String, String>)>,
    spent_beside: Vec<Observation>,
}

impl Step {
    pub fn chat(&self) -> &Arc<Chat> {
        &self.chat
    }

    pub fn now(&self) -> i64 {
        self.chat.now()
    }

    pub fn refuse_start(&mut self, reason: impl Into<String>) {
        self.start_refusal = reason.into();
    }

    /// What someone asks the agent beside the conversation, until the mapper says that it asked.
    pub fn question(&self) -> Option<Question> {
        self.chat.beside.unsent()
    }

    /// Whether someone still waits for the answer to that question.
    pub fn awaits(&self, question: &str) -> bool {
        self.chat.beside.awaits(question)
    }

    pub fn asked(&mut self, question: Question) {
        self.asked = Some(question.id);
    }

    pub fn answered_beside(&mut self, question: &str, answer: Result<String, String>) {
        self.answered_beside.push((question.into(), answer));
    }

    /// What the answer to that question used, for a harness that states no cost of the whole session.
    pub fn spent_beside(&mut self, question: &str, model: String, used: &chatlog::Usage) {
        self.spent_beside.push(spent_beside(question, model, used));
    }

    pub fn hold_inputs(&mut self, inputs: Vec<String>) {
        self.batch.holding = Some(inputs);
    }

    pub async fn stored_input(&self, id: &str, due: &[Input]) -> Option<Input> {
        if let Some(input) = due.iter().find(|input| input.id == id) {
            return Some(input.clone());
        }
        self.chat
            .log()
            .stored()
            .await
            .ok()?
            .into_iter()
            .find(|input| input.id == id)
    }

    pub fn set_state(&mut self, state: Vec<u8>) {
        self.batch.state = Some(state);
    }

    pub fn wake(&mut self, at: i64) {
        self.wake = at;
    }

    pub fn stopping(&self) -> bool {
        self.stopping != 0
    }

    pub fn report(&mut self, activity: Activity) {
        self.activity = Some(activity);
    }

    pub fn compacting(&mut self, open: bool) {
        self.compacting = Some(open);
    }

    /// Says how the compaction that the input asked for ended.
    pub fn compacted(&mut self, input: &str, failed: &str) {
        if input.is_empty() {
            return;
        }
        let result = match failed.is_empty() {
            true => CompactionResult::Compacted,
            false => CompactionResult::Failed,
        };
        self.compacted.push(harness::Compaction {
            input: input.into(),
            result,
            reason: failed.into(),
            ..harness::Compaction::default()
        });
    }

    pub fn model_called(&mut self, at: i64, call: ModelCall) {
        self.model_calls.push((at, call));
    }

    pub fn idle(&mut self, idle: bool) {
        self.idle = Some(idle);
    }

    /// Says what the agent has to do soon, however much a model has to do, if anything.
    pub fn has_asked(&mut self, asked: Option<Asked>) {
        self.awaits = Some(asked.unwrap_or_default());
    }

    fn still(&self) -> Still {
        let was = &self.head.still;
        let since = |goes_on: bool, since: i64| match goes_on && since != 0 {
            true => since,
            false => self.chat.wall(),
        };
        let idle = self.idle.unwrap_or(was.idle_since != 0);
        let was_asked = Asked {
            what: was.asked.clone(),
            request: was.request.clone(),
            opens: was.opens,
        };
        let asked = self.awaits.clone().unwrap_or_else(|| was_asked.clone());
        Still {
            idle_since: if idle { since(true, was.idle_since) } else { 0 },
            asked_at: match asked.what.is_empty() {
                true => 0,
                false => since(asked == was_asked, was.asked_at),
            },
            asked: asked.what,
            request: asked.request,
            opens: asked.opens,
        }
    }

    /// Whether attn ends the agent.
    pub fn ending(&self) -> bool {
        self.head.ending.is_some() || self.batch.ending.is_some()
    }

    /// Whether attn ends the agent with this step, for it has had nothing to do for long enough.
    pub fn ends_rested(&self) -> bool {
        !self.ending() && self.chat.has_rested(&self.still())
    }

    pub fn stop(&mut self) {
        self.restart(false);
    }

    /// Ends the agent. Another starts after it when that is asked for now or was before.
    pub fn restart(&mut self, again: bool) {
        let again = again || self.batch.ending.is_some_and(|ending| ending.again);
        let at = self.chat.wall();
        self.batch.ending = Some(Ending { again, at });
    }

    pub fn set_applied(&mut self, applied: Applied) {
        self.applied = applied.clone();
        self.batch.applied = Some(applied);
    }

    pub fn set_background(&mut self, running: Vec<BackgroundTask>) {
        self.batch.background = Some(running);
    }

    pub fn settle_model(
        &mut self,
        harness: &str,
        model: &str,
        effort: &str,
        notice: Option<Add>,
        mut failed: Option<(i64, String)>,
    ) {
        if let Some((pick_gen, _)) = &failed {
            if self.head.model_pick.generation != *pick_gen {
                return;
            }
            if !self.head.model_pick.open {
                failed = None;
            }
        }
        self.desired.harness = harness.into();
        self.desired.model = LaunchModel::recorded(model);
        self.desired.effort = effort.into();
        self.batch.settle_model = Some(SettleModel {
            expected_gen: self.head.desired_gen,
            harness: harness.into(),
            model: self.desired.model.clone(),
            effort: effort.into(),
            notice,
            failed,
        });
    }

    pub fn switching(&self) -> bool {
        self.chat.leaves_for(&self.head).is_some()
    }

    /// Whether this step has failed a run, so that what is stored waits for the next message.
    pub fn holds_back(&self) -> bool {
        self.batch.fails_a_run() && !self.switching()
    }

    pub fn next_seq(&self) -> i64 {
        self.head.out_seq + self.batch.out.len() as i64 + 1
    }

    /// Gives the line's number.
    pub fn send(&mut self, line: String) -> i64 {
        self.batch.out.push(line);
        self.head.out_seq + self.batch.out.len() as i64
    }

    pub fn wait_for(&mut self, wait: Wait) {
        self.batch.waits.push(wait);
    }

    pub fn answered(&mut self, rpc: i64) {
        self.answered.push(rpc);
    }

    pub fn hold(&mut self, hold: Hold) {
        self.batch.hold.push(hold);
    }

    pub fn release(&mut self, call: &str) {
        if !self.released(call) {
            self.batch.released.push(call.into());
        }
    }

    pub fn released(&self, call: &str) -> bool {
        self.batch.released.iter().any(|released| released == call)
    }

    pub fn holds(&self) -> Vec<Hold> {
        [&self.held[..], &self.batch.hold].concat()
    }

    pub async fn person(&self) -> Author {
        self.chat.h.person().await
    }

    pub async fn say(&mut self, id: String, text: String) {
        let input = Input {
            id,
            author: self.person().await,
            text,
            turn: TurnUse::Queue,
            ..Input::default()
        };
        self.input(InputChange::Take(Box::new(input)));
    }

    /// Whether a call waits on the person's answer.
    fn awaits_answer(&self) -> bool {
        let unanswered = self
            .held
            .iter()
            .filter(|hold| hold.answer.choice.is_empty());
        let mut asked = self.batch.hold.iter().chain(unanswered);
        asked.any(|hold| !self.released(&hold.call))
    }

    /// Names the place in the harness's session that the newest entry ends at.
    pub fn mark(&mut self, at: impl Into<String>) {
        let mut added = self.batch.entries.iter().rev();
        let newest = added.find_map(|change| match change {
            Change::Add(add) => Some(add.id.clone()),
            Change::Place { id, .. } => Some(id.clone()),
            _ => None,
        });
        self.mark_entry(newest.unwrap_or_default(), at);
    }

    /// Names the place in the harness's session that the entry with that id ends at.
    pub fn mark_entry(&mut self, entry: String, at: impl Into<String>) {
        self.batch.places.push(Place {
            entry,
            at: at.into(),
            before_instructions: self.applied.instructions_sent,
        });
    }

    /// Whether this step adds the entry already, which the log does not have before the step is over.
    pub fn adds(&self, id: &str) -> bool {
        let mut changes = self.batch.entries.iter();
        changes.any(|change| matches!(change, Change::Add(add) if add.id == id))
    }

    pub fn change(&mut self, change: Change) {
        self.batch.entries.push(change);
    }

    pub fn input(&mut self, change: InputChange) {
        self.batch.inputs.push(change);
    }

    pub fn set_agent_session(&mut self, id: impl Into<String>) {
        self.batch.agent_session = id.into();
    }

    pub fn set_agent_config(&mut self, config: impl Into<String>) {
        self.batch.agent_config = config.into();
    }

    pub fn set_caught_up(&mut self) {
        self.batch.caught_up = true;
    }

    pub fn forget_agent_session(&mut self) {
        self.batch.forget_agent_session = true;
    }

    /// Has the chat go on in a new session, which its next prompt tells the whole chat.
    pub fn lose_session(&mut self, session: &str) {
        self.batch.lost_session = session.into();
    }
}

/// Carries a chat's agent from its transport to the log and from the log to the agent, one step at a time.
pub(super) struct Conn {
    agent: Arc<dyn LiveAgent>,
    mapper: Box<dyn Mapper>,
    chat: Arc<Chat>,
    wake: i64,
    sent: i64,
    /// The position of the log that the last step read, -1 before the first.
    seen: i64,
    questions: u64,
    pub(super) host_gone: bool,
    /// Why the agent cannot be watched, for the next step to fail with.
    pub(super) unwatched: Option<Error>,
    /// Why the agent may still act on the words it was given, so that they stay with it.
    pub(super) unfenced: Option<Error>,
    waited: Option<Waited>,
}

impl Conn {
    pub(super) fn new(chat: Arc<Chat>, agent: Arc<dyn LiveAgent>) -> Conn {
        Conn {
            mapper: chat.mapper(),
            agent,
            chat,
            wake: 0,
            sent: 0,
            seen: -1,
            questions: 0,
            host_gone: false,
            unwatched: None,
            unfenced: None,
            waited: None,
        }
    }

    pub(super) fn look(&mut self, head: &Head) {
        self.waited = Waited::look(self.waited, head, self.chat.host().clock());
    }

    pub(super) fn next_due(&self, head: &Head) -> Option<Due> {
        self.chat.next_due(head, self.waited.as_ref(), self.wake)
    }

    pub(super) fn is_of(&self, journal: &str) -> bool {
        self.agent.journal() == journal
    }

    /// Whether a step has something to do besides what the agent wrote.
    fn is_due(&self, head: &Head) -> bool {
        let now = millis_of(self.chat.host().clock().wall());
        let alarm = self.next_due(head).is_some_and(|due| due.at <= now);
        alarm || head.position != self.seen || self.chat.beside.changes() != self.questions
    }

    pub(super) async fn has_work(&self, head: &Head) -> Result<bool, Error> {
        if self.is_due(head) || self.host_gone || self.unwatched.is_some() {
            return Ok(true);
        }
        let new = self.agent.read(head.journal.offset, 1).await?;
        Ok(!matches!(new, TransportRead::Lines { lines, .. } if lines.is_empty()))
    }

    /// Takes one step from that place in the journal, and commits nothing when there is none to take, or when the agent could
    /// not be fenced. An error gives the run up, and its words go back to the person.
    pub(super) async fn step(&mut self, ctx: &CancelCtx, task: TaskStep) -> Result<(), Error> {
        let Err(err) = self.try_step(ctx, task).await else {
            return Ok(());
        };
        if ctx.err().is_some() || is_storage_failure(&err) {
            return Err(err);
        }
        match self.fence(ctx).await {
            true => Err(err),
            false => Ok(()),
        }
    }

    async fn fence(&mut self, ctx: &CancelCtx) -> bool {
        let transport = self.chat.h.transport();
        let journal = self.agent.journal();
        let fenced = transport.fence(ctx, &self.chat, &journal).await;
        self.unfenced = fenced.err();
        self.unfenced.is_none()
    }

    async fn try_step(&mut self, ctx: &CancelCtx, task: TaskStep) -> Result<(), Error> {
        if let Some(err) = self.unwatched.take() {
            return Err(err);
        }
        let head = self.chat.log.head().await?;
        if head.open_journal() != Some(&self.agent.journal()) {
            return Ok(());
        }
        self.look(&head);
        let offset = task.from.offset;
        let (mut lines, ack_seq) = match self.agent.read(offset, MAX_BATCH_LINES).await? {
            TransportRead::Lines { lines, ack_seq } => (lines, ack_seq),
            TransportRead::Exited => return self.close_journal(task).await,
            TransportRead::NoJournal(_) if offset > 0 => return self.close_journal(task).await,
            TransportRead::NoJournal(_) if self.host_gone => (Vec::new(), None),
            TransportRead::NoJournal(err) => return Err(err.into()),
        };
        let host_gone = lines.is_empty() && self.host_gone;
        if host_gone {
            let stderr = self.agent.exit_stderr().await;
            lines.push(TransportLine::host_gone(offset, stderr));
        }
        if lines.is_empty() && !self.is_due(&head) {
            return Ok(());
        }
        if lines.is_empty()
            && let Some(why) = self.chat.overdue(&head, self.waited.as_ref())
        {
            if !self.fence(ctx).await {
                return Ok(());
            }
            task.give_up_silent(why, self.chat.now()).await?;
            return Ok(());
        }
        (self.seen, self.questions) = (head.position, self.chat.beside.changes());
        self.read_on(ctx, task, lines, ack_seq, host_gone).await?;
        self.send(ctx).await
    }

    /// Notes that the log has all of a journal whose end it read before, or whose folder is gone.
    async fn close_journal(&self, task: TaskStep) -> Result<(), Error> {
        let offset = task.from.offset;
        let batch = Batch {
            journal_ended: self.agent.journal(),
            ..Batch::default()
        };
        let committed = task.commit_step(batch, Next::GoOn(offset)).await?;
        if committed.returned_words {
            self.chat.return_unread().await;
        }
        self.agent.cleanup().await
    }

    async fn read_on(
        &mut self,
        ctx: &CancelCtx,
        task: TaskStep,
        lines: Vec<TransportLine>,
        ack_seq: Option<u64>,
        host_gone: bool,
    ) -> Result<(), Error> {
        let journaled = lines.last().map(|line| line.end);
        let (mut passed, mut ended, mut received) = (0, false, Vec::new());
        for TransportLine { at, event, end } in lines {
            let what = match event {
                TransportEvent::Marker => continue,
                TransportEvent::Passed { seq } => {
                    passed = passed.max(seq);
                    continue;
                }
                TransportEvent::FromAgent { text, unterminated } => {
                    Got::Line { text, unterminated }
                }
                TransportEvent::Exited { code, stderr } => {
                    ended = true;
                    let head = self.chat.log.head().await?;
                    Got::Exited(Exit {
                        code,
                        host_gone,
                        stderr,
                        read: self.read_by_agent(&head, passed).await?,
                    })
                }
            };
            let at = millis_of(clock::process().wall_at(at_millis(at)));
            received.push(Received { end, at, what });
        }
        self.chat.sync_desired().await?;
        let mut step = self.next_step().await?;
        step.got = received;
        self.mapper.step(&mut step).await?;
        let drops_idle_compact = moves_idle_compact(&step);
        let read = ReadMeta {
            journaled,
            ack_seq,
            passed,
            ended,
        };
        match self.commit(ctx, task, step, read).await {
            Err(err) if drops_idle_compact && cause::<Conflict>(&*err).is_some() => {
                self.mapper = self.chat.mapper();
                Ok(())
            }
            committed => committed,
        }
    }

    async fn next_step(&self) -> Result<Step, Error> {
        let held = self.chat.log.read_step().await?;
        let attn_sent = held.stored.iter().any(|input| input.from.is_some());
        Ok(Step {
            in_bot_chat: attn_sent && self.chat.is_a_bots().await,
            desired: held.head.desired.clone(),
            applied: held.head.applied.clone(),
            head: held.head,
            agent: Agent {
                id: self.agent.id().into(),
                credentials: self.agent.credentials(),
            },
            stored: held.stored,
            waiting: held.waiting,
            held: held.held,
            going_back: held.going_back,
            got: Vec::new(),
            chat: self.chat.clone(),
            batch: Batch::default(),
            answered: Vec::new(),
            wake: 0,
            stopping: self.chat.stopping().await,
            activity: None,
            idle: None,
            awaits: None,
            compacting: None,
            compacted: Vec::new(),
            model_calls: Vec::new(),
            start_refusal: String::new(),
            asked: None,
            answered_beside: Vec::new(),
            spent_beside: Vec::new(),
        })
    }

    async fn commit(
        &mut self,
        ctx: &CancelCtx,
        task: TaskStep,
        mut step: Step,
        meta: ReadMeta,
    ) -> Result<(), Error> {
        let ReadMeta {
            journaled,
            ack_seq,
            passed,
            ended,
        } = meta;
        let (awaits_answer, read) = (step.awaits_answer(), step.head.position);
        let ends_rested = step.ends_rested();
        let mut batch = std::mem::take(&mut step.batch);
        batch.journal = journaled.map(|offset| Mark {
            host: self.agent.journal(),
            offset,
        });
        (batch.passed, batch.answered) = (passed, std::mem::take(&mut step.answered));
        if !ended {
            batch.holding.get_or_insert_with(Vec::new);
            if ends_rested {
                let at = self.chat.wall();
                batch.ending = Some(Ending { again: false, at });
            }
            batch.still = Some(step.still());
        }
        if ended {
            batch.journal_ended = self.agent.journal();
            batch.out.clear();
            batch.waits.clear();
            batch.passed = step.head.out_seq;
            for wait in &step.waiting {
                if !batch.answered.contains(&wait.rpc) {
                    batch.answered.push(wait.rpc);
                }
            }
        }
        let from_user = |change: &Change| matches!(change, Change::Add(add) if matches!(add.data, Data::User(_)));
        let logs_user = batch.entries.iter().any(from_user);
        let answers = batch.entries.iter().any(answers_run);
        let last_spent = ended && batch.entries.iter().any(ends_with_usage);
        let rolls_back = batch.inputs.iter().any(rolls_back_input);
        let (committing, committed) = commit_points(self.chat.h.def().protocol);
        pausepoint::at(committing).await;
        crashpoint::at(committing).await;
        if let Some(stopping) = ctx.err() {
            return Err(stopping.into());
        }
        let run_ended = |change: &Change| {
            matches!(
                change,
                Change::Add(Add {
                    data: Data::End(_),
                    ..
                })
            )
        };
        let was_to_stop = step.head.ending.is_some() && batch.entries.iter().any(run_ended);
        let stops = (batch.ending.is_some() || was_to_stop) && !ended;
        let next = journaled.unwrap_or(task.from.offset);
        let allowed = self.chat.allowed_in(&batch);
        let result = match task.commit_step(batch, Next::GoOn(next)).await {
            Ok(result) => result,
            Err(err) => {
                self.chat.forget_allowed(&allowed);
                let to = journaled.unwrap_or(-1);
                return Err(super::doing(format!("chat: commit journal to {to}"), err));
            }
        };
        if let Some(seq) = ack_seq {
            self.agent.ack(seq);
        }
        let head = result.head;
        let dropped_compactions = result.dropped_compactions;
        let returned_words = result.returned_words;
        self.chat.forget_allowed(&allowed);
        pausepoint::at(committed).await;
        crashpoint::at(committed).await;
        if ended {
            self.agent.cleanup().await?;
        }
        let chat = &self.chat;
        let events = chat.host().events();
        if logs_user {
            events.logged(chat.id.as_str());
        }
        for (at, call) in step.model_calls {
            events
                .model_called(chat.id.as_str(), at_millis(at), call)
                .await;
        }
        if let Some(question) = &step.asked {
            chat.beside.sent(question, self.agent.id());
        }
        for (question, answer) in step.answered_beside {
            chat.beside.answer(&question, answer);
        }
        for spent in step.spent_beside {
            chat.report_beside(spent).await;
        }
        if last_spent {
            chat.report_usage().await;
        }
        if !step.start_refusal.is_empty() {
            chat.beside.drop_question(&step.start_refusal);
            chat.set_start_refusal(step.start_refusal);
        } else if answers {
            chat.clear_start_refusal();
        }
        if rolls_back || returned_words {
            chat.return_unread().await;
        }
        for dropped in dropped_compactions {
            chat.compaction_failed(&dropped.id, &dropped.why).await;
        }
        if let Some(idle) = step.idle {
            match idle {
                true => chat.sync_compact_timer(ctx).await,
                false => chat.disarm_compact_timer().await,
            }
        }
        if step.compacting == Some(false) {
            chat.compaction(false).await;
        }
        chat.sync_pick_failure().await;
        if let Some(Activity { working, turned }) = step.activity {
            chat.report_read_at(read, &head, working, turned, awaits_answer)
                .await;
        }
        if step.compacting == Some(true) {
            chat.compaction(true).await;
        }
        for compacted in step.compacted {
            events.compaction(chat.id.as_str(), compacted).await;
        }
        self.wake = step.wake;
        if stops {
            chat.stop_soon(self.agent.journal());
        }
        if step.stopping != 0 {
            chat.stopped(step.stopping).await;
        }
        Ok(())
    }

    /// The newest line that the agent read before it ended.
    async fn read_by_agent(&self, head: &Head, passed: i64) -> Result<i64, Error> {
        let owed = self.chat.log.outbox().await?;
        let read = owed.first().map_or(head.out_seq, |line| line.seq - 1);
        Ok(read.max(passed))
    }

    async fn send(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        let owed = self.chat.log.outbox().await?;
        for line in owed {
            if line.seq <= self.sent {
                continue;
            }
            match self.agent.write(ctx, line.seq, &line.text).await? {
                Written::Sent => {}
                Written::Closed => return Ok(()),
            }
            pausepoint::at(points::CHAT_LINE_WRITTEN).await;
            self.sent = line.seq;
        }
        Ok(())
    }
}

struct ReadMeta {
    journaled: Option<i64>,
    ack_seq: Option<u64>,
    passed: i64,
    ended: bool,
}

fn answers_run(change: &Change) -> bool {
    match change {
        Change::Add(Add {
            data: Data::End(end),
            ..
        }) => end.outcome == Outcome::ANSWERED,
        _ => false,
    }
}

fn ends_with_usage(change: &Change) -> bool {
    let Change::Add(Add {
        data: Data::End(end),
        ..
    }) = change
    else {
        return false;
    };
    end.usage.is_some()
}

fn moves_idle_compact(step: &Step) -> bool {
    step.batch.inputs.iter().any(|change| match change {
        InputChange::Move(to) if to.to == InputState::SENT => step
            .stored
            .iter()
            .any(|input| input.id == to.id && input.compact == CompactTrigger::IDLE),
        _ => false,
    })
}

fn rolls_back_input(change: &InputChange) -> bool {
    match change {
        InputChange::Move(to) => to.to == InputState::WITHDRAWN || to.to == InputState::UNSENT,
        InputChange::MarkUnsent(_) => true,
        _ => false,
    }
}

fn commit_points(protocol: Protocol) -> (&'static str, &'static str) {
    match protocol {
        Protocol::StreamJson => (
            points::STREAM_JSON_BATCH_COMMITTING,
            points::STREAM_JSON_BATCH_COMMITTED,
        ),
        _ => (points::CHAT_BATCH_COMMITTING, points::CHAT_BATCH_COMMITTED),
    }
}
