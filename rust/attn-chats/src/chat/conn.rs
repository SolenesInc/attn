use std::sync::Arc;
use std::time::Duration;

use attn_adapters::chatdef::Protocol;
use attn_foundation::crashpoint;
use attn_harness::Error;
use attn_harness::chatlog::{
    self, Add, Applied, Approval, ApprovalState, Author, BackgroundTask, Batch, Change, Data,
    Desired, End, Failure, FailureKind, Head, Hold, Input, InputChange, InputState,
    MAX_BATCH_LINES, Mark, Outcome, Place, SessionRef, SettleModel, Wait,
};
use attn_harness::harness::{self, CHAT_WAKE_TIMER, CompactionResult, ModelCall, TurnUse};
use attn_ptyhost::harnesshost::{self, Host, Watch, journal_path, read_exit};
use attn_rt::{CancelCtx, clock, files, pausepoint};
use attn_transcript::sessioncost::Observation;
use futures_util::future::{BoxFuture, OptionFuture};

use super::beside::Question;
use super::compaction::input_of;
use super::journal::{JournalEvent, JournalLine, exited_at, has_ended, read_journal};
use super::resume::{open_compaction, running_calls};
use super::spent::spent_beside;
use super::{Chat, at_millis, millis_of, remove_folder};
use crate::points;

/// An agent, and the host that runs it.
#[derive(Clone)]
pub struct Agent {
    pub(crate) credentials: Option<u64>,
    pub host: Arc<Host>,
    pub id: String,
}

impl Agent {
    pub(super) fn dir(&self) -> String {
        self.host.agent_dir(&self.id)
    }

    /// The name of the agent's journal in the chat's log.
    pub fn journal(&self) -> String {
        [self.host.incarnation(), &self.id].join("/")
    }
}

/// The host and the agent whose journal goes by that name.
pub fn journal_of(mark: &str) -> Option<(&str, &str)> {
    let (incarnation, agent) = mark.split_once('/')?;
    (!incarnation.is_empty() && !agent.is_empty()).then_some((incarnation, agent))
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

    fn resolve_model(&self, agent_config: &str, id: &str) -> String;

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
}

#[derive(Clone, Debug, Default)]
pub struct Spawn {
    pub argv: Vec<String>,
    pub env: Vec<String>,
    pub dir: String,
    pub out: Vec<String>,
    pub state: Option<Vec<u8>>,
    pub applied: Option<Applied>,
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

    pub async fn ending(&self) -> bool {
        self.chat.leaving(&self.agent).await
    }

    pub async fn stop(&self) {
        self.chat.stop_agent(&self.agent).await;
    }

    pub async fn restart(&self, again: bool) {
        self.chat.restart_agent(&self.agent, again).await;
    }

    pub fn set_applied(&mut self, applied: Applied) {
        self.applied = applied.clone();
        self.batch.applied = Some(applied);
    }

    pub fn set_background(&mut self, running: Vec<BackgroundTask>) {
        self.batch.background = Some(running);
    }

    pub fn settle_model(&mut self, harness: &str, model: &str, effort: &str, notice: Option<Add>) {
        self.desired.harness = harness.into();
        self.desired.model = model.into();
        self.desired.effort = effort.into();
        self.batch.settle_model = Some(SettleModel {
            expected_gen: self.head.desired_gen,
            harness: harness.into(),
            model: model.into(),
            effort: effort.into(),
            notice,
        });
    }

    pub fn switching(&self) -> bool {
        self.chat.leaves_for(&self.head).is_some()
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
}

/// What a connection waits on for its agent: a watch of the host, or none when the host is gone.
type Watching = Option<Watch>;

/// Carries a chat's agent from its journal to the log and from the log to the agent, until the agent has ended.
pub(super) struct Conn {
    agent: Agent,
    mapper: Box<dyn Mapper>,
    chat: Arc<Chat>,
    wake: i64,
}

enum Stepped {
    Goes,
    Ended,
}

impl Conn {
    pub(super) fn new(chat: Arc<Chat>, agent: Agent) -> Conn {
        Conn {
            mapper: chat.mapper(),
            agent,
            chat,
            wake: 0,
        }
    }

    /// Returns once the agent has ended and the log has all it wrote.
    pub(super) async fn run(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        self.chat.report_usage().await;
        let mut watch = self.watch(ctx).await?;
        let mut sent = 0;
        let mut seen = -1;
        let mut questions = 0;
        loop {
            if let Some(ended) = ctx.err() {
                return Err(ended.into());
            }
            let head = self.chat.log.head().await?;
            if head.journal_ended == self.agent.journal() {
                return remove_folder(&self.agent.dir()).await;
            }
            let offset = match head.journal.host == self.agent.journal() {
                true => head.journal.offset,
                false => 0,
            };
            let mut lines = match self.read(offset).await? {
                Read::Lines(lines) => lines,
                Read::Exited => return remove_folder(&self.agent.dir()).await,
                Read::NoJournal if offset > 0 => return Ok(()),
                Read::NoJournal if watch.is_none() => Vec::new(),
                Read::NoJournal => {
                    let journal = journal_path(&self.agent.dir());
                    return Err(format!("open {journal}: no such file or directory").into());
                }
            };
            let host_gone = lines.is_empty() && watch.is_none();
            if host_gone {
                lines.push(JournalLine::host_gone(offset));
            }
            let read = lines.len();
            let changes = self.chat.beside.changes();
            if read > 0 || head.position != seen || self.due() || changes != questions {
                (seen, questions) = (head.position, changes);
                if let Stepped::Ended = self.step(ctx, lines, host_gone).await? {
                    return Ok(());
                }
            }
            sent = self.send(ctx, sent).await?;
            if read < MAX_BATCH_LINES {
                watch = self.wait(ctx, watch, seen).await?;
            }
        }
    }

    /// Ends the agent, and then in the log what is open for it, with why as the reason. Asks nothing of the mapper, which can
    /// be what fails, and leaves the next one no state, so that it does not go on with the run.
    pub(super) async fn give_up(&mut self, ctx: &CancelCtx, why: &str) -> Result<(), Error> {
        if self.chat.log.head().await?.journal_ended == self.agent.journal() {
            return Ok(());
        }
        self.end_agent(ctx).await?;
        let mut step = self.next_step().await?;
        let end = End {
            calls: running_calls(&self.chat.log).await?,
            model: step.applied.model.clone(),
            harness: self.chat.h.id().clone(),
            at: step.now(),
            ..End::failed(Failure {
                model: self.model_run(&step.applied),
                ..Failure::new(FailureKind::AttnFailed, why)
            })
        };
        let message = end.why();
        let compaction = open_compaction(&self.chat.log).await?;
        if let Some(compaction) = &compaction {
            step.change(compaction.failed(&message));
            step.compacted(input_of(Some(compaction)), &message);
        }
        for call in step.held.clone() {
            self.withdraw(&mut step, &call.call).await?;
        }
        step.change(Change::Add(Add {
            id: format!("end/{}/given-up/{}", self.agent.id, step.head.position),
            data: Data::End(end),
        }));
        step.set_state(Vec::new());
        step.set_background(Vec::new());
        step.compacting(false);
        step.report(Activity {
            working: false,
            turned: true,
        });
        self.commit(ctx, step, None, 0, true).await
    }

    /// The model that this agent runs, or none while it has not said that it runs one.
    fn model_run(&self, applied: &Applied) -> String {
        match applied.agent == self.agent.id {
            true => applied.model.clone(),
            false => String::new(),
        }
    }

    async fn withdraw(&self, step: &mut Step, call: &str) -> Result<(), Error> {
        if let Some(entry) = self.chat.log.entry(call).await?
            && let Data::Call(shown) = &*entry.data
            && let Some(approval) = &shown.approval
        {
            let mut shown = shown.clone();
            shown.approval = Some(Approval {
                state: ApprovalState::CANCELLED,
                ..approval.clone()
            });
            step.change(Change::Set {
                id: call.into(),
                data: Data::Call(shown),
            });
        }
        step.release(call);
        Ok(())
    }

    /// Returns once the agent has ended.
    async fn end_agent(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let mut watch = self.watch(ctx).await?;
        match self.chat.end_agent(ctx, &self.agent).await {
            Err(err) if err.is_agent_stopping() => {}
            Err(err) if cannot_be_told(&err) => return Ok(()),
            ended => ended?,
        }
        while let Some(watching) = watch {
            let journal = journal_path(&self.agent.dir());
            if files::run(move |fs| has_ended(fs, &journal)).await? {
                break;
            }
            tokio::select! {
                err = ctx.done() => return Err(err.into()),
                () = watching.woken() => watch = Some(watching),
                () = watching.lost() => {
                    drop(watching);
                    watch = self.watch(ctx).await?;
                }
            }
        }
        Ok(())
    }

    async fn read(&self, offset: i64) -> Result<Read, Error> {
        let journal = journal_path(&self.agent.dir());
        files::run(move |fs| {
            Ok(match read_journal(fs, &journal, offset, MAX_BATCH_LINES)? {
                None => Read::NoJournal,
                Some(lines)
                    if lines.is_empty() && offset > 0 && exited_at(fs, &journal, offset) =>
                {
                    Read::Exited
                }
                Some(lines) => Read::Lines(lines),
            })
        })
        .await
    }

    async fn watch(&self, ctx: &CancelCtx) -> Result<Watching, Error> {
        match self.agent.host.watch(ctx, &self.agent.id).await {
            Ok(watch) => Ok(Some(watch)),
            Err(harnesshost::Error::Gone) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    /// Waits until the agent wrote, the log changed, the mapper asked to step again, or the host is lost. Each of them makes
    /// the caller read all again, so nothing is lost with the ones that did not win.
    async fn wait(&self, ctx: &CancelCtx, watch: Watching, seen: i64) -> Result<Watching, Error> {
        let Some(watch) = watch else {
            return Ok(None);
        };
        let now = self.chat.host().clock();
        let mut alarm = (self.wake != 0).then(|| {
            let after = self.wake.saturating_sub(self.chat.now()).max(0);
            now.new_timer(CHAT_WAKE_TIMER, Duration::from_millis(after as u64))
        });
        let due = OptionFuture::from(alarm.as_mut().map(|alarm| alarm.fired()));
        let committed = async {
            if self.chat.log.wait(ctx, seen).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        let rests = async {
            pausepoint::at(points::CHAT_RESTS).await;
            std::future::pending::<()>().await;
        };
        tokio::select! {
            biased;
            err = ctx.done() => return Err(err.into()),
            () = watch.woken() => {}
            () = committed => {}
            () = self.chat.beside.changed.notified() => {}
            Some(_) = due => {}
            () = watch.lost() => {
                drop(watch);
                return self.watch(ctx).await;
            }
            () = rests => {}
        }
        Ok(Some(watch))
    }

    fn due(&self) -> bool {
        self.wake != 0 && self.chat.now() >= self.wake
    }

    async fn step(
        &mut self,
        ctx: &CancelCtx,
        lines: Vec<JournalLine>,
        host_gone: bool,
    ) -> Result<Stepped, Error> {
        self.chat.sync_desired().await?;
        let mut step = self.next_step().await?;
        let journaled = lines.last().map(|line| line.end);
        let (mut passed, mut ended) = (0, false);
        for JournalLine { at, event, end } in lines {
            let what = match event {
                JournalEvent::Started { .. } => continue,
                JournalEvent::ToAgent { seq, .. } => {
                    passed = passed.max(seq);
                    continue;
                }
                JournalEvent::FromAgent { text, unterminated } => Got::Line { text, unterminated },
                JournalEvent::Exited { code } => {
                    ended = true;
                    let dir = self.agent.dir();
                    let exit = files::run(move |fs| read_exit(fs, &dir)).await;
                    let stderr = exit.map(|exit| exit.stderr).unwrap_or_default();
                    Got::Exited(Exit {
                        code,
                        host_gone,
                        stderr,
                        read: self.read_by_agent(&step.head, passed).await?,
                    })
                }
            };
            let at = millis_of(clock::process().wall_at(at_millis(at)));
            step.got.push(Received { end, at, what });
        }
        self.mapper.step(&mut step).await?;
        self.commit(ctx, step, journaled, passed, ended).await?;
        Ok(if ended { Stepped::Ended } else { Stepped::Goes })
    }

    async fn next_step(&self) -> Result<Step, Error> {
        let held = self.chat.log.read_step().await?;
        let attn_sent = held.stored.iter().any(|input| input.from.is_some());
        Ok(Step {
            in_bot_chat: attn_sent && self.chat.is_a_bots().await,
            desired: held.head.desired.clone(),
            applied: held.head.applied.clone(),
            head: held.head,
            agent: self.agent.clone(),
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
        mut step: Step,
        journaled: Option<i64>,
        passed: i64,
        ended: bool,
    ) -> Result<(), Error> {
        let awaits_answer = step.awaits_answer();
        let mut batch = std::mem::take(&mut step.batch);
        batch.journal = journaled.map(|offset| Mark {
            host: self.agent.journal(),
            offset,
        });
        (batch.passed, batch.answered) = (passed, std::mem::take(&mut step.answered));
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
        let answers = batch.entries.iter().any(answers_run);
        let last_spent = ended && batch.entries.iter().any(ends_with_usage);
        let rolls_back = batch.inputs.iter().any(rolls_back_input);
        let (committing, committed) = commit_points(self.chat.h.def().protocol);
        pausepoint::at(committing).await;
        crashpoint::at(committing).await;
        let head = self.chat.commit(ctx, batch).await.map_err(|err| {
            let to = journaled.unwrap_or(-1);
            super::doing(format!("chat: commit journal to {to}"), err)
        })?;
        pausepoint::at(committed).await;
        crashpoint::at(committed).await;
        if ended {
            remove_folder(&self.agent.dir()).await?;
        }
        let chat = &self.chat;
        let events = chat.host().events();
        for (at, call) in step.model_calls {
            events.model_called(&chat.id, at_millis(at), call).await;
        }
        if let Some(question) = &step.asked {
            chat.beside.sent(question, &self.agent.id);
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
        if rolls_back {
            chat.drain_rings().await;
        }
        if let Some(idle) = step.idle {
            chat.rest(&self.agent, idle).await;
            match idle {
                true => chat.sync_compact_timer(ctx).await,
                false => chat.disarm_compact_timer().await,
            }
        }
        if step.compacting == Some(false) {
            chat.compaction(false).await;
        }
        if let Some(Activity { working, turned }) = step.activity {
            chat.report(&head, working, turned, awaits_answer).await;
        }
        if step.compacting == Some(true) {
            chat.compaction(true).await;
        }
        for compacted in step.compacted {
            events.compaction(&chat.id, compacted).await;
        }
        self.wake = step.wake;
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

    async fn send(&self, ctx: &CancelCtx, mut sent: i64) -> Result<i64, Error> {
        let owed = self.chat.log.outbox().await?;
        for line in owed {
            if line.seq <= sent {
                continue;
            }
            let host = &self.agent.host;
            match host.write(ctx, &self.agent.id, line.seq, &line.text).await {
                Ok(_) => {}
                Err(err) if cannot_be_told(&err) => return Ok(sent),
                Err(err) => return Err(err.into()),
            }
            pausepoint::at(points::CHAT_LINE_WRITTEN).await;
            sent = line.seq;
        }
        Ok(sent)
    }
}

/// What a journal has after a place in it.
enum Read {
    Lines(Vec<JournalLine>),
    Exited,
    NoJournal,
}

/// Whether the agent has ended, is ending, or went with its host.
fn cannot_be_told(err: &harnesshost::Error) -> bool {
    *err == harnesshost::Error::Gone || err.is_agent_not_found() || err.is_agent_stopping()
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
