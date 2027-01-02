//! A chat between the user and an agent program that attn runs without a terminal. The chat's log holds all of it. An
//! agent's host keeps what the agent wrote until the log has it, so a daemon that stops at any point goes on from there.

mod adapter;
mod beside;
mod call_acts;
mod calls;
mod catchup;
mod checkout;
mod compaction;
mod conn;
mod connections;
mod deadlines;
mod goback;
mod harness;
mod idle;
mod instructions;
mod journal;
mod model;
mod permission;
mod pictures;
mod plan_limits;
mod program;
mod pump;
mod reconcile;
mod resume;
mod sign_in;
mod spent;
mod started;
mod switch;
mod tail;
#[cfg(test)]
mod tests;
mod tools;
mod transcript;
mod transport;
mod turn;
mod words;

pub use adapter::*;
pub use beside::Question;
pub use call_acts::Acted;
pub use calls::*;
pub use catchup::*;
pub use compaction::*;
pub use conn::*;
pub(crate) use connections::{Connections, Snapshot, UNSUBSCRIBED, limit_in_words};
pub(crate) use goback::Uncut;
pub use harness::*;
pub use journal::*;
pub use pictures::*;
pub(crate) use plan_limits::{FIVE_HOURS, MONTH, Period, PlanLimits, WEEK};
pub use program::*;
pub use pump::*;
pub use reconcile::*;
pub use sign_in::*;
pub(crate) use started::Seed;
pub use tail::*;
pub use tools::*;
pub use transport::*;
pub use turn::*;
pub use words::*;

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_claude_sdk::approvaljudge;
use attn_foundation::crashpoint;
use attn_harness::chatlog::{
    self, Add, AdmitRequest, AgentWork, Answer, Approval, ApprovalChoice, ApprovalState, Author,
    BackgroundTask, Batch, CARD_ENTRY, CONTINUING_INPUT, Change, CompactTrigger, Conflict, Data,
    End, Ending, Failure, FailureKind, Head, Input, InputChange, InputState, Mark, Move, Next,
    NotRunning, Notice, NoticeEvent, Outcome, PickChange, RequestCommand, RequestOutcome,
    STOP_UNSENT, StoredRequest, TaskStep, given_back, given_up_end, is_storage_failure,
    sent_alone_end, stays,
};
use attn_harness::harness::{
    self as api, BOT_CHAT_TOOLS, BOT_TOOLS, CHAT_END_TIMER, CompactionResult, Host, LaunchRequest,
    Left, PickTurn, Reporter, STOP_HOLD, SessionID, Stop, StopTargetOver, TurnEvent, TurnUse,
};
use attn_harness::{Error, Named as _, cause, timeline};
use attn_protocol::{ApprovalRule, ChatFrom, ChatStopTarget, ChatUnreadMessage, Session};
use attn_rt::files::Fs;
use attn_rt::golang::filepath::join;
use attn_rt::golang::quote;
use attn_rt::{BoxFuture, CancelCtx, files, pausepoint, random};
use futures_util::future::OptionFuture;
use parking_lot::Mutex as ShortMutex;
use tokio::sync::futures::Notified;
use tokio::sync::{Mutex, Notify, oneshot, watch};

use crate::points;
use beside::{Beside, GOT_MESSAGE, STOPPED};
use deadlines::{Due, END_TRIPWIRE};
use idle::CompactTimer;
use model::{from_model, pick_id};
use resume::{failure_it_stands_on, last_run, open_compaction, ran_unprompted, run_open};
use transcript::EndedLog;
use transport::wait_ended;

pub const PAGE_SIZE: i64 = 64;

const COMPACTION_TRIGGER: &str = "auto";

pub struct Chat {
    h: Harness,
    id: SessionID,
    log: chatlog::Chat,
    store: Arc<chatlog::Log>,

    /// Held while an agent starts, so that a chat never gets two.
    state: Mutex<State>,
    syncing: Mutex<()>,
    /// Held while a report goes out, so that reports arrive in the order of the log.
    reported: Mutex<Reported>,
    draining: ShortMutex<HashSet<String>>,
    /// What the tasks go on with from one step to the next.
    conn: Mutex<Option<Conn>>,
    starting: ShortMutex<Option<Starting>>,
    /// The agent that started last, until the chat follows it.
    started: ShortMutex<Option<Arc<dyn LiveAgent>>>,
    /// True once the first step of the agent that the chat follows is over. After a restart that step tells how the last daemon
    /// left the run, so no stop goes to the agent before.
    first_step_over: ShortMutex<watch::Sender<bool>>,
    start_refused: ShortMutex<Option<String>>,
    beside: Beside,
    /// Told when something is asked of the chat, for a watcher that waits because the storage failed.
    asked: Notify,
    /// True once the chat has closed and its harness holds it no more.
    gone: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    /// The journal that a watcher follows.
    follows: Option<String>,
    closing: bool,
    /// The log stays when the chat closes, because the chat may come back.
    keeps_log: bool,
    stop_asked: u64,
    stop_sent: u64,
    compact: Option<CompactTimer>,
    compact_gen: u64,
}

#[derive(Default)]
struct Reported {
    position: i64,
    /// The newest turn that the session was told of. A failure that the log could not take puts it ahead of the log.
    turn: u64,
    /// The end of the newest run when the chat last came to rest, or when this daemon loaded the chat.
    rested: i64,
    /// The end of the newest run that was judged on whether it calls the user.
    judged: i64,
    working: bool,
    waiting: bool,
    background: bool,
    compacting: bool,
    /// The chat is shown as failed.
    failed: bool,
    /// The session waits for a report, whatever the log says.
    is_awaited: bool,
    pick_failure: Option<Option<FailureKind>>,
}

/// What the start of an agent needs that the log does not have.
struct Starting {
    agent: String,
    dir: String,
    /// What the log gets with the agent, and not at all when that does not start.
    extra: Batch,
    ctx: CancelCtx,
}

/// An error, and what attn was doing when it came.
#[derive(Debug)]
struct Doing {
    what: String,
    err: Error,
}

impl fmt::Display for Doing {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}: {}", self.what, self.err)
    }
}

impl std::error::Error for Doing {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.err)
    }
}

pub(crate) fn doing(what: impl Into<String>, err: impl Into<Error>) -> Error {
    let (what, err) = (what.into(), err.into());
    Doing { what, err }.into()
}

pub(crate) fn at_millis(ms: i64) -> SystemTime {
    let from_epoch = Duration::from_millis(ms.unsigned_abs());
    match ms < 0 {
        true => UNIX_EPOCH - from_epoch,
        false => UNIX_EPOCH + from_epoch,
    }
}

pub(crate) fn millis_of(at: SystemTime) -> i64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

pub(crate) async fn exists(path: &str) -> io::Result<bool> {
    let path = path.to_string();
    files::run(move |fs| found(fs, &path)).await
}

fn found(fs: &Fs, path: &str) -> io::Result<bool> {
    match fs.metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

/// Go's os.RemoveAll of a folder: one that is not there is no error.
pub(crate) async fn remove_folder(path: &str) -> Result<(), Error> {
    let folder = path.to_string();
    let removed = files::run(move |fs| fs.remove_dir_all(folder)).await;
    match removed {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            Err(doing(format!("remove {path}"), err))
        }
        _ => Ok(()),
    }
}

pub(crate) const ATTN_AUTHOR: &str = "attn";

pub(crate) fn attn_author() -> Author {
    Author {
        id: ATTN_AUTHOR.into(),
        name: "attn".into(),
    }
}

/// Names attn itself as the source of its input.
fn from_attn() -> ChatFrom {
    ChatFrom {
        kind: attn_protocol::ChatFromKind::Attn,
        name: "attn".into(),
        ..ChatFrom::default()
    }
}

pub fn first_interrupt(stored: &[Input]) -> Option<&Input> {
    stored.iter().find(|input| input.turn == TurnUse::Interrupt)
}

/// Ends the run of words that no agent read, because the harness's agent did not start.
pub fn not_started(harness: &str, head: &Head, failure: Failure) -> End {
    let wanted = from_model(head).filter(|model| model.harness == harness);
    let failure = Failure {
        model: wanted.map_or_else(String::new, |model| model.id),
        ..failure
    };
    End {
        stop_reason: STOP_UNSENT.into(),
        not_started: true,
        harness: harness.into(),
        ..End::failed(failure)
    }
}

/// Gives back each stored input. Their messages are one run, which ends as end says.
pub fn unsent(stored: &[Input], end: &End, at: i64) -> (Vec<InputChange>, Vec<Change>) {
    let (inputs, mut entries) = given_back(stored, &end.why(), at);
    let last = stored
        .iter()
        .rfind(|input| input.compact.is_empty())
        .or_else(|| {
            end.compact_has_own_fix()
                .then(|| {
                    stored
                        .iter()
                        .rfind(|input| input.compact == CompactTrigger::REQUEST)
                })
                .flatten()
        });
    if let Some(last) = last {
        entries.push(Change::Add(Add {
            id: format!("end/{}", last.id),
            data: Data::End(End { at, ..end.clone() }),
        }));
    }
    (inputs, entries)
}

fn told() -> (Box<dyn FnOnce() + Send>, oneshot::Receiver<()>) {
    let (tell, told) = oneshot::channel();
    let done = Box::new(move || {
        let _ = tell.send(());
    });
    (done, told)
}

fn moved(input: &Input, to: InputState) -> InputChange {
    InputChange::Move(Move {
        id: input.id.clone(),
        to,
        ..Move::default()
    })
}

/// The number of a turn at that position of the log. A session takes a turn only when its number is above the last one, so a
/// turn that the log did not move for gets the number after that.
fn next_turn(last: u64, position: i64) -> u64 {
    (position as u64).max(last + 1)
}

struct RunningAgent {
    tracker: Arc<dyn ProcessTracker>,
    journal: String,
}

impl Drop for RunningAgent {
    fn drop(&mut self) {
        self.tracker.ended(&self.journal);
    }
}

/// What a chat found when it went on with what was left of its agent.
#[derive(Default)]
struct WentOn {
    follows: bool,
    /// Why a task that was left could not end as it should.
    failed: Option<Error>,
}

fn rests(state: &attn_protocol::SessionState) -> bool {
    matches!(
        state,
        attn_protocol::SessionState::Idle | attn_protocol::SessionState::WaitingInput
    )
}

fn background_work(tasks: &[BackgroundTask]) -> Vec<attn_protocol::BackgroundTask> {
    let work = tasks.iter().map(|task| attn_protocol::BackgroundTask {
        id: Some(task.id.clone()),
        kind: Some(task.kind.to_string()),
        description: Some(task.description.clone()),
        ..attn_protocol::BackgroundTask::default()
    });
    work.collect()
}

/// Go's rand.Text.
fn random_text() -> String {
    const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let random = random::bytes(26);
    let letters = random.iter().map(|byte| LETTERS[usize::from(byte % 32)]);
    letters.map(char::from).collect()
}

fn offers(approval: &Approval, patterns: &[String]) -> bool {
    let commands = approval.commands.iter();
    let commands: Vec<Vec<String>> = commands.map(|c| c.clone().unwrap_or_default()).collect();
    approval.choices.iter().any(|choice| {
        let keeps = choice.iter().flatten();
        let keeps: Vec<u32> = keeps.map(|&n| u32::try_from(n).unwrap_or(0)).collect();
        let shown = approvaljudge::patterns(&commands, &keeps);
        shown.len() == patterns.len() && patterns.iter().all(|pattern| shown.contains(pattern))
    })
}

fn changes_inputs(batch: &Batch) -> bool {
    !batch.inputs.is_empty()
        || !batch.entries.is_empty()
        || batch.request.is_some()
        || batch.cancel_holds
        || batch.stopped_at.is_some()
}

impl Chat {
    pub fn id(&self) -> &str {
        self.id.as_str()
    }

    pub fn log(&self) -> &chatlog::Chat {
        &self.log
    }

    pub fn harness(&self) -> &Harness {
        &self.h
    }

    pub fn host(&self) -> &Arc<dyn Host> {
        self.h.host()
    }

    pub fn now(&self) -> i64 {
        millis_of(self.host().clock().now())
    }

    pub(super) fn wall(&self) -> i64 {
        millis_of(self.host().clock().wall())
    }

    pub(crate) fn mapper(self: &Arc<Self>) -> Box<dyn Mapper> {
        self.h.mapper_of(self)
    }

    pub(crate) fn logf(&self, line: &str) {
        let line = format!("{}: chat {}: {line}", self.h.id(), self.id);
        self.host().logf(&line);
    }

    fn epoch(&self) -> &str {
        self.id.as_str()
    }

    async fn start(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        self.start_batch(ctx, None, Batch::default(), None, false)
            .await
    }

    /// Commits the batch and has an agent serve the chat's stored inputs: the one that runs, or a new one. A chat that leaves
    /// goes in the turn, when the caller has one.
    async fn start_batch(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        launch: Option<&LaunchRequest>,
        extra: Batch,
        turn: Option<PickTurn>,
        need_stored: bool,
    ) -> Result<(), Error> {
        let mut state = self.state.lock().await;
        if state.closing {
            return Err("the chat is closing".into());
        }
        if let Some(req) = &extra.request
            && let Some(existing) = self.log.request(&req.id).await?
        {
            return existing.into_result();
        }
        if self.go_on(&mut state).await?.follows {
            let mut ends = self.log.head().await?.ending.is_some();
            if changes_inputs(&extra) {
                if !extra.inputs.is_empty() {
                    self.sync_desired().await?;
                }
                self.log.commit(extra).await?;
            }
            self.asked.notify_waiters();
            if let Some(launch) = launch {
                let dir = launch.dir.clone();
                ends |= files::outside(move |fs| found(fs, &dir)).await?;
            }
            if ends {
                self.end_agent(launch.is_some()).await?;
            }
            return Ok(());
        }
        let turned = self.go_back(ctx).await?;
        let head = self.log.head().await?;
        if self.leaves_for(&head).is_some() {
            if changes_inputs(&extra) {
                self.log.commit(extra).await?;
            }
            return self.park(&mut state, turn).await;
        }
        if (turned || need_stored) && extra.inputs.is_empty() && self.log.stored().await?.is_empty()
        {
            return Ok(());
        }
        if !self.hold(&head).await? {
            return match extra.inputs.is_empty() {
                true => Ok(()),
                false => Err(self.not_held(&head)),
            };
        }
        let sessions = self.host().sessions();
        sessions.refuse_start(self.id.as_str()).await?;
        let head = self.sync_desired().await?;
        let dir = launch.map(|launch| launch.dir.clone()).unwrap_or_default();
        self.outlast(ctx, &head).await?;
        let id = format!("{}-{}", self.id, random::hex(4));
        *self.starting.lock() = Some(Starting {
            agent: id.clone(),
            dir,
            extra,
            ctx: ctx.clone(),
        });
        let life = self.host().life().ctx();
        let started = life.wait(self.log.start(&id, self.clone())).await?;
        if let Err(err) = started {
            let unkept = self.started.lock().take();
            if let Some(agent) = unkept {
                let _ = self
                    .h
                    .transport()
                    .stop(life, self, &agent.journal(), StopKind::Discard)
                    .await;
            }
            return Err(err);
        }
        self.follow(&mut state).await?;
        Ok(())
    }

    /// Goes on with the tasks that a daemon or a failed storage left, and with the agent that runs.
    async fn go_on(self: &Arc<Self>, state: &mut State) -> Result<WentOn, Error> {
        if state.follows.is_some() {
            return Ok(WentOn {
                follows: true,
                failed: None,
            });
        }
        if self.log.head().await?.harness != *self.h.id() {
            return Ok(WentOn::default());
        }
        let life = self.host().life().ctx();
        let mut failed = life.wait(self.log.finish(self.clone())).await?.err();
        if let Some(err) = &failed {
            self.logf(&format!("finish what was left of its agent: {err}"));
        }
        if let Some(err) = failed.take_if(|err| is_storage_failure(err)) {
            return Err(err);
        }
        let follows = self.follow(state).await?;
        Ok(WentOn { follows, failed })
    }

    /// Returns once the agent of a run that attn gave up has ended, so that no other starts beside it.
    async fn outlast(self: &Arc<Self>, ctx: &CancelCtx, head: &Head) -> Result<(), Error> {
        let Some(agent) = self.open_agent(ctx, &head.journal.host).await? else {
            return Ok(());
        };
        self.end_on_host(ctx, &agent).await
    }

    async fn end_on_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        agent: &Arc<dyn LiveAgent>,
    ) -> Result<(), Error> {
        if !agent.exists().await? || agent.has_ended().await? {
            return Ok(());
        }
        let stop = agent.journal();
        ctx.wait(self.log.stop(&stop, self.clone())).await??;
        let clock = self.host().clock();
        let (within, _deadline) = clock.with_timeout(ctx, CHAT_END_TIMER, END_TRIPWIRE);
        wait_ended(agent.as_ref(), &within).await.map_err(|err| {
            let name = &self.h.def().harness.display_name;
            doing(format!("wait for the end of the last {name}"), err)
        })
    }

    async fn open_agent(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        journal: &str,
    ) -> Result<Option<Arc<dyn LiveAgent>>, Error> {
        if journal.is_empty() {
            return Ok(None);
        }
        self.h.transport().open(ctx, self, journal).await
    }

    async fn open_agent_of(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        harness: &str,
        journal: &str,
    ) -> Result<Option<Arc<dyn LiveAgent>>, Error> {
        if journal.is_empty() {
            return Ok(None);
        }
        self.h.transport_of(harness).open(ctx, self, journal).await
    }

    fn track_running(&self, journal: &str, pid: i32, host_pid: i32) -> Option<RunningAgent> {
        if pid <= 0 {
            return None;
        }
        let tracker = self.h.deps().tracker.clone()?;
        tracker.started(journal, self.id.as_str(), pid, host_pid);
        Some(RunningAgent {
            tracker,
            journal: journal.into(),
        })
    }

    /// Starts to watch the chat's agent. False when it has none.
    async fn follow(self: &Arc<Self>, state: &mut State) -> Result<bool, Error> {
        if state.follows.is_some() {
            return Ok(true);
        }
        let head = self.log.head().await?;
        let Some(journal) = head.open_journal() else {
            return Ok(false);
        };
        let started = self.started.lock().take();
        let agent = match started.filter(|agent| agent.journal() == journal) {
            None => self.open_agent(self.host().life().ctx(), journal).await?,
            started => started,
        };
        let Some(agent) = agent else {
            return Ok(false);
        };
        if !agent.exists().await? {
            let gone = Batch {
                journal_ended: journal.into(),
                ..Batch::default()
            };
            self.log.commit(gone).await?;
            self.return_unread().await;
            return Ok(false);
        }
        let running = match agent.pids().await {
            Some((pid, host_pid)) => self.track_running(journal, pid, host_pid),
            None => None,
        };
        state.follows = Some(journal.into());
        *self.first_step_over.lock() = watch::Sender::new(false);
        self.report_usage().await;
        let held = self.host().clock().hold();
        self.host()
            .life()
            .go("chat", self.clone().watch(agent, running, held));
        Ok(true)
    }

    fn watch(
        self: Arc<Self>,
        agent: Arc<dyn LiveAgent>,
        running: Option<RunningAgent>,
        held: attn_rt::clock::Hold,
    ) -> BoxFuture<()> {
        Box::pin(async move {
            let life = self.host().life().clone();
            let ctx = life.ctx();
            let mut held = Some(held);
            loop {
                let handed = self.hand_on(ctx, &agent, &mut held).await;
                self.first_step_over.lock().send_replace(true);
                let Err(err) = handed else {
                    break;
                };
                let mut asked = pin!(self.asked.notified());
                asked.as_mut().enable();
                if ctx.err().is_some() {
                    return;
                }
                self.logf(&format!("agent {}: {err}", agent.id()));
                *self.conn.lock().await = None;
                if !self.pause(ctx, &err, asked, &mut held).await {
                    break;
                }
            }
            drop(held);
            drop(running);
            *self.conn.lock().await = None;
            if ctx.err().is_none() {
                self.agent_ended(ctx, &agent).await;
            }
        })
    }

    /// Has a task take up what is new from the agent or in the log, until the agent has ended or its run was given up. Fails
    /// when the log cannot be read or written.
    async fn hand_on(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        agent: &Arc<dyn LiveAgent>,
        clock_held: &mut Option<attn_rt::clock::Hold>,
    ) -> Result<(), Error> {
        let journal = agent.journal();
        let mut watch = agent.watch(ctx).await;
        if self.log.head().await?.ending.is_some() {
            self.stop_soon(journal.clone());
        }
        loop {
            if let Some(ended) = ctx.err() {
                return Err(ended.into());
            }
            let head = self.log.head().await?;
            if head.open_journal() != Some(&journal) {
                if !agent.has_ended().await.unwrap_or(false) && agent.exists().await? {
                    let why = "its agent was given up";
                    let turned = self.has_turned(&head).await;
                    self.after_given_up(ctx, agent, &head, turned, why, clock_held)
                        .await;
                } else {
                    clock_held.take();
                    self.end_given_up(ctx, agent).await;
                }
                return Ok(());
            }
            let mut held = self.conn.lock().await;
            if held.as_ref().is_none_or(|conn| !conn.is_of(&journal)) {
                *held = Some(Conn::new(self.clone(), agent.clone()));
            }
            let conn = held.as_mut().expect("it was just put there");
            conn.host_gone = matches!(watch, Ok(None));
            let watching = watch.unwrap_or_else(|err| {
                conn.unwatched = Some(err);
                None
            });
            conn.look(&head);
            let has_work = conn.has_work(&head).await;
            let due = conn.next_due(&head);
            drop(held);
            if has_work.unwrap_or(true) {
                watch = Ok(watching);
                let drained = self.log.drain(head.journal.clone(), self.clone());
                let Err(err) = ctx.wait(drained).await? else {
                    match self.unfenced().await {
                        Some(err) => {
                            self.tell_unfenced(&err).await;
                            return Err(err);
                        }
                        None => continue,
                    }
                };
                if ctx.err().is_some() || is_storage_failure(&err) {
                    return Err(err);
                }
                if self.log.head().await?.open_journal() == Some(&journal) {
                    return Err(err);
                }
                self.logf(&format!("agent {}: {err}", agent.id()));
                self.beside.drop_question(&err.to_string());
                let head = self.log.head().await?;
                let (ended, why) = (self.ended_with(agent.as_ref()).await, err.to_string());
                if ended.as_ref().is_some_and(|end| end.not_started) {
                    self.set_start_refusal(why.clone());
                }
                self.after_given_up(ctx, agent, &head, ended.is_some(), &why, clock_held)
                    .await;
                return Ok(());
            }
            watch = self
                .wait(ctx, agent, watching, due, head.position, clock_held)
                .await;
        }
    }

    async fn unfenced(&self) -> Option<Error> {
        self.conn.lock().await.as_mut()?.unfenced.take()
    }

    /// Tells the person why their words stay with the agent.
    async fn tell_unfenced(&self, why: &Error) {
        let notice = Notice {
            event: NoticeEvent::INFO,
            text: why.to_string(),
            at: self.now(),
            ..Notice::default()
        };
        let batch = Batch {
            entries: vec![Change::Add(Add {
                id: format!("unfenced/{}", random::hex(8)),
                data: Data::Notice(notice),
            })],
            ..Batch::default()
        };
        if let Err(err) = self.log.commit(batch).await {
            self.logf(&format!("tell why its words stay with the agent: {err}"));
        }
    }

    /// Gives the words back that wait to go on from another place, as the agent does not make room for that.
    async fn stay_after(self: &Arc<Self>, why: &str) {
        let Ok(Some(input)) = self.log.going_back().await else {
            return;
        };
        if let Err(err) = self.log.commit(stays(&input, why, self.now())).await {
            self.logf(&format!("give back the words of its go-back: {err}"));
            return;
        }
        self.return_words().await;
    }

    /// The end of the chat's newest run, when it ended because that agent was given up. One that had nothing to do ends no run.
    async fn ended_with(&self, agent: &dyn LiveAgent) -> Option<End> {
        let last = last_run(&self.log, false).await.unwrap_or_default().end;
        let given_up = given_up_end(agent.id());
        last.filter(|ended| ended.id.starts_with(&given_up))
            .map(|ended| ended.end)
    }

    /// Ends the agent of a run that was given up.
    async fn after_given_up(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        agent: &Arc<dyn LiveAgent>,
        head: &Head,
        turned: bool,
        why: &str,
        held: &mut Option<attn_rt::clock::Hold>,
    ) {
        let fenced = self.h.transport().fence(ctx, self, &agent.journal()).await;
        if let Err(err) = &fenced {
            self.logf(&format!("fence agent {}: {err}", agent.id()));
        }
        if fenced.is_ok() {
            self.stay_after(why).await;
        }
        self.compaction(false).await;
        match fenced {
            Ok(()) => {
                self.report(head, false, turned, false).await;
                self.return_unread().await;
            }
            Err(err) => {
                self.tell_unfenced(&err).await;
                self.report_paused(&err).await;
            }
        }
        self.report_dropped_compactions_at(head.position, why).await;
        held.take();
        self.end_given_up(ctx, agent).await;
    }

    async fn report_dropped_compactions_at(&self, position: i64, fallback_why: &str) {
        let Ok(page) = self.log.page(0, PAGE_SIZE).await else {
            return;
        };
        for entry in page.entries {
            if entry.changed != position {
                continue;
            }
            let Data::Notice(notice) = &*entry.data else {
                continue;
            };
            if notice.event != NoticeEvent::COMPACTION_FAILED {
                continue;
            }
            let id = entry
                .id
                .strip_prefix("n/unsent/c/")
                .or_else(|| entry.id.split_once("/c/in/").map(|(_, id)| id));
            let Some(id) = id.filter(|id| !id.is_empty()) else {
                continue;
            };
            let reason = notice
                .compaction
                .as_ref()
                .map(|c| c.message.as_str())
                .filter(|why| !why.is_empty())
                .unwrap_or(fallback_why);
            self.compaction_failed(id, reason).await;
        }
    }

    async fn end_given_up(self: &Arc<Self>, ctx: &CancelCtx, agent: &Arc<dyn LiveAgent>) {
        let ended = async {
            self.end_on_host(ctx, agent).await?;
            agent.cleanup().await
        };
        if let Err(err) = ended.await {
            self.logf(&format!("stop agent {}: {err}", agent.id()));
        }
    }

    /// Waits until the agent wrote, the log changed, the mapper asked to step again, or the host is lost. Each of them makes
    /// the caller read all again, so nothing is lost with the ones that did not win.
    async fn wait(
        &self,
        ctx: &CancelCtx,
        agent: &Arc<dyn LiveAgent>,
        watch: Option<Box<dyn LiveWatch>>,
        due: Option<Due>,
        seen: i64,
        held: &mut Option<attn_rt::clock::Hold>,
    ) -> Result<Option<Box<dyn LiveWatch>>, Error> {
        let Some(watch) = watch else {
            return Ok(None);
        };
        let clock = self.host().clock();
        let mut alarm = due.map(|due| clock.new_timer_at(due.timer, at_millis(due.at)));
        let due = OptionFuture::from(alarm.as_mut().map(|alarm| alarm.fired()));
        let committed = async {
            if self.log.wait(ctx, seen).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        let mut held_to_drop = held.take();
        let rests = async {
            held_to_drop.take();
            pausepoint::at(points::CHAT_RESTS).await;
            std::future::pending::<()>().await;
        };
        let next = tokio::select! {
            biased;
            err = ctx.done() => return Err(err.into()),
            () = watch.woken() => clock.hold(),
            () = committed => clock.hold(),
            () = self.beside.changed.notified() => clock.hold(),
            Some(_) = due => clock.hold(),
            () = watch.lost() => {
                drop(watch);
                *held = Some(clock.hold());
                return agent.watch(ctx).await;
            }
            () = rests => unreachable!(),
        };
        *held = Some(next);
        Ok(Some(watch))
    }

    async fn take_step(self: &Arc<Self>, ctx: &CancelCtx, step: TaskStep) -> Result<(), Error> {
        let journal = &step.from.host;
        let mut held = self.conn.lock().await;
        if held.as_ref().is_none_or(|conn| !conn.is_of(journal)) {
            let agent = self.open_agent(ctx, journal).await?;
            let agent = agent.ok_or_else(|| format!("no agent has the journal {journal}"))?;
            *held = Some(Conn::new(self.clone(), agent));
        }
        let conn = held.as_mut().expect("it was just put there");
        let stepped = conn.step(ctx, step).await;
        self.first_step_over.lock().send_replace(true);
        stepped
    }

    /// Starts the agent with that id, or finds the one that a daemon before this one started.
    async fn start_agent(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: String,
        step: TaskStep,
    ) -> Result<(), Error> {
        let starting = self
            .starting
            .lock()
            .take_if(|starting| starting.agent == id);
        let mut starting = starting.unwrap_or_else(|| Starting {
            agent: id.clone(),
            dir: String::new(),
            extra: Batch::default(),
            ctx: ctx.clone(),
        });
        if starting.dir.is_empty()
            && let Some(session) = self.host().sessions().get(self.id.as_str()).await
        {
            starting.dir = session.directory.into_unverified_string();
        }
        let ctx = &starting.ctx;
        let head = self.log.head().await?;
        let spawning = Spawning {
            dir: starting.dir,
            agent: id,
            desired: head.desired,
            desired_gen: head.desired_gen,
            applied: head.applied,
            in_server: false,
        };
        let started = self.h.transport().start(ctx, self, spawning).await?;
        let batch = Batch {
            journal: Some(Mark {
                host: started.agent.journal(),
                offset: 0,
            }),
            out: started.out,
            state: started.state,
            applied: started.applied,
            lost_session: started.lost_session,
            ..starting.extra
        };
        *self.started.lock() = Some(started.agent);
        step.commit(batch, Next::Done).await?;
        Ok(())
    }

    /// Has the transport end the agent with that journal. One that has ended or went with its host is no error.
    async fn stop_on_host(self: &Arc<Self>, ctx: &CancelCtx, journal: &str) -> Result<(), Error> {
        if journal.is_empty() {
            return Ok(());
        }
        crashpoint::at(points::CHAT_AGENT_STOPPING).await;
        pausepoint::at(points::CHAT_AGENT_STOPPING).await;
        let transport = match self.log.head().await {
            Ok(head) if head.journal.host == journal => self.h.transport_of(&head.harness),
            _ => self.h.transport().clone(),
        };
        transport.stop(ctx, self, journal, StopKind::Stop).await
    }

    /// Reports the run as failed, and waits until something is asked of the chat. The agent stays the chat's own meanwhile,
    /// so that no other starts beside it. False when the chat closes.
    async fn pause(
        &self,
        ctx: &CancelCtx,
        why: &Error,
        asked: Pin<&mut Notified<'_>>,
        held: &mut Option<attn_rt::clock::Hold>,
    ) -> bool {
        if self.state.lock().await.closing {
            return false;
        }
        self.beside.drop_question(&why.to_string());
        self.compaction(false).await;
        self.report_paused(why).await;
        held.take();
        let _ = ctx.wait(asked).await;
        *held = Some(self.host().clock().hold());
        true
    }

    async fn agent_ended(self: &Arc<Self>, ctx: &CancelCtx, agent: &Arc<dyn LiveAgent>) {
        let ending = self.log.head().await.ok().and_then(|head| head.ending);
        let (closing, keeps_log) = {
            let mut state = self.state.lock().await;
            state.follows = None;
            (state.closing, state.keeps_log)
        };
        let waits = self.beside.outlives(agent.id(), ending.is_some());
        let again = waits || ending.is_some_and(|ending| ending.again);
        crashpoint::at(points::CHAT_AGENT_ENDED).await;
        pausepoint::at(points::CHAT_AGENT_ENDED).await;
        if closing {
            self.let_go(ctx, keeps_log).await;
        } else if again {
            self.serve_question(ctx).await;
        } else {
            self.come_to_rest(ctx).await;
        }
        pausepoint::at(points::CHAT_AGENT_END_HANDLED).await;
    }

    async fn come_to_rest(self: &Arc<Self>, ctx: &CancelCtx) {
        if self.log.going_back().await.is_ok_and(|to| to.is_some()) {
            let _ = self.serve_stored(ctx).await;
            return;
        }
        let Ok(turn) = self.turn_to_leave(ctx).await else {
            return;
        };
        let Ok(head) = self.log.head().await else {
            return;
        };
        if self.leaves_for(&head).is_some() {
            let _ = self.claim(ctx, turn).await;
            return;
        }
        drop(turn);
        if head.taken_from(self.h.id()) {
            return;
        }
        if self.log.due().await.is_ok_and(|due| !due.is_empty()) {
            let _ = self.serve_stored(ctx).await;
            return;
        }
        if self.has_turned(&head).await {
            self.report(&head, false, true, false).await;
        }
        self.sync_compact_timer(ctx).await;
    }

    /// Ends the chat's agent. What that is for is stored first, so that a daemon that dies here goes on with it.
    async fn end_agent(self: &Arc<Self>, again: bool) -> Result<(), Error> {
        let batch = Batch {
            ending: Some(Ending {
                again,
                at: self.wall(),
            }),
            ..Batch::default()
        };
        let head = self.log.commit(batch).await?;
        if let Some(journal) = head.open_journal() {
            self.stop_soon(journal.into());
        }
        Ok(())
    }

    fn stop_soon(self: &Arc<Self>, journal: String) {
        let chat = self.clone();
        let mut first_step_over = self.first_step_over.lock().subscribe();
        self.host().life().go("chatStop", async move {
            let ctx = chat.host().life().ctx();
            let is_over = first_step_over.wait_for(|is_over| *is_over);
            if ctx.wait(is_over).await.is_err() {
                return;
            }
            let stopped = ctx.wait(chat.log.stop(&journal, chat.clone())).await;
            let Ok(Err(err)) = stopped else {
                return;
            };
            let waited = chat.log.due().await.is_ok_and(|due| !due.is_empty());
            let agent = chat.h.transport().agent_id(&journal);
            chat.logf(&format!("stop agent {agent}: {err}"));
            let head = match chat.log.head().await {
                Ok(head) if head.open_journal() != Some(&journal) => return,
                Ok(head) => head,
                Err(_) => return chat.report_paused(&err).await,
            };
            if let Err(fence_err) = chat
                .h
                .transport_of(&head.harness)
                .fence(ctx, &chat, &journal)
                .await
            {
                chat.logf(&format!("fence agent {agent}: {fence_err}"));
                chat.tell_unfenced(&fence_err).await;
                return chat.report_paused(&fence_err).await;
            }
            chat.stay_after(&err.to_string()).await;
            if waited {
                chat.fail_to_start(&err).await;
            }
        });
    }

    /// Goes on with what the last daemon left: its tasks, and the agent that ran. False when there is none.
    async fn take_up(self: &Arc<Self>) -> Result<bool, Error> {
        let went_on = self.go_on(&mut *self.state.lock().await).await?;
        if went_on.follows {
            return Ok(true);
        }
        let head = self.log.head().await?;
        let journal = &head.journal.host;
        let given_up = match head.journal_ended == *journal {
            true => self
                .open_agent_of(self.host().life().ctx(), &head.harness, journal)
                .await
                .unwrap_or_else(|err| {
                    self.logf(&format!("find the agent of {journal}: {err}"));
                    None
                }),
            false => None,
        };
        match given_up {
            Some(agent) => {
                let (chat, life) = (self.clone(), self.host().life().clone());
                self.host().life().go("chatStop", async move {
                    chat.end_given_up(life.ctx(), &agent).await;
                });
            }
            None => self.remove_journal(&head.harness, journal).await,
        }
        if let Some(err) = went_on.failed
            && !self.log.due().await?.is_empty()
        {
            self.fail_to_start(&err).await;
        }
        Ok(false)
    }

    /// Starts the agent that was to follow the last one. When none can start, such as on an outpost whose home is not
    /// connected yet, the run stays open for the next message.
    async fn start_after_last(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        let ending = self.log.head().await?.ending;
        match ending.is_some_and(|ending| ending.again) && !self.has_agent().await {
            true => self.start(ctx).await,
            false => Ok(()),
        }
    }

    async fn has_agent(&self) -> bool {
        self.state.lock().await.follows.is_some()
    }

    async fn report_rested(&self) -> Result<(), Error> {
        let head = self.log.head().await?;
        if self.has_agent().await {
            return Ok(());
        }
        let turned = self.has_turned(&head).await;
        let shown = self.shown_state().await;
        let rested = rests(&shown);
        if rested
            || (turned || shown == attn_protocol::SessionState::Launching)
                && !head.journal.host.is_empty()
        {
            self.report(&head, false, turned, false).await;
        }
        Ok(())
    }

    async fn close(self: &Arc<Self>, keeps_log: bool) {
        let follows = {
            let mut state = self.state.lock().await;
            state.keeps_log = keeps_log && (state.keeps_log || !state.closing);
            state.closing = true;
            state.stop_compact_timer();
            state.follows.clone()
        };
        let Some(journal) = follows else {
            return self.let_go(self.host().life().ctx(), keeps_log).await;
        };
        if let Err(err) = self.end_agent(false).await {
            self.logf(&format!("note that its agent ends: {err}"));
            let ctx = self.host().life().ctx();
            if let Err(err) = self.stop_on_host(ctx, &journal).await {
                self.logf(&format!("stop its agent: {err}"));
            }
        }
        self.asked.notify_waiters();
    }

    /// Waits until a chat that closes and keeps its log has let go, so that another can take it up again. False for any
    /// other.
    async fn has_gone(&self, ctx: &CancelCtx) -> Result<bool, Error> {
        let comes_back = {
            let state = self.state.lock().await;
            state.closing && state.keeps_log
        };
        if !comes_back {
            return Ok(false);
        }
        let mut gone = self.gone.subscribe();
        ctx.wait(gone.wait_for(|gone| *gone)).await??;
        Ok(true)
    }

    async fn let_go(self: &Arc<Self>, ctx: &CancelCtx, keeps_log: bool) {
        self.disarm_compact_timer().await;
        self.settle_rings_on_remove().await;
        self.forget_all_allowed();
        if let Ok(head) = self.log.head().await {
            self.remove_journal(&head.harness, &head.journal.host).await;
        }
        let log = EndedLog(&self.log);
        let was_read = self.host().events().log_ended(self.id.as_str(), &log).await;
        if was_read && !keeps_log {
            self.remove(ctx).await;
        }
        self.store.end_waits(self.id.as_str());
        self.h.forget(self).await;
        self.gone.send_replace(true);
    }

    async fn remove(&self, ctx: &CancelCtx) {
        self.forget_files(ctx).await;
        if let Err(err) = remove_folder(&self.folder()).await {
            self.logf(&format!("remove its files: {err}"));
        }
        if let Err(err) = self.store.remove(self.id.as_str()).await {
            self.logf(&format!("remove its log: {err}"));
        }
    }

    /// Where a mapper keeps files of the chat that are not in its log. It goes with the log.
    pub fn folder(&self) -> String {
        join(&[self.host().data_dir(), "chats", self.id.as_str()])
    }

    async fn remove_journal(self: &Arc<Self>, harness: &str, mark: &str) {
        if mark.is_empty() {
            return;
        }
        let ctx = self.host().life().ctx();
        let _ = self
            .h
            .transport_of(harness)
            .stop(ctx, self, mark, StopKind::Cleanup)
            .await;
    }

    /// Whether a chat that rests is not shown yet as the log has it.
    async fn has_turned(&self, head: &Head) -> bool {
        let reported = self.reported.lock().await;
        match reported.position {
            0 => match self.shown_state().await {
                attn_protocol::SessionState::Working
                | attn_protocol::SessionState::PendingApproval => true,
                attn_protocol::SessionState::Launching => head.waits_after_failure,
                _ => false,
            },
            _ => reported.working || reported.waiting,
        }
    }

    async fn report(&self, head: &Head, working: bool, turned: bool, waiting: bool) {
        self.report_read_at(head.position, head, working, turned, waiting)
            .await;
    }

    /// Reports what was made of the log as it was at the position, unless something newer was reported meanwhile. A run that
    /// ended is reported from where its end is.
    async fn report_read_at(
        &self,
        read: i64,
        head: &Head,
        working: bool,
        turned: bool,
        waiting: bool,
    ) {
        if head.position > 0 {
            self.sync_pick_failure().await;
        }
        let mut reported = self.reported.lock().await;
        let position = head.position;
        let told_from = match turned && !working && !waiting {
            true => position,
            false => read,
        };
        if position <= 0 || reported.position > told_from {
            return;
        }
        let awaited = std::mem::take(&mut reported.is_awaited);
        let background = !working && !waiting && !head.background.is_empty();
        let host = self.host();
        let first = reported.position == 0;
        let session = match first {
            true => host
                .sessions()
                .get(self.id.as_str())
                .await
                .unwrap_or_default(),
            false => Session::default(),
        };
        let shown = session.state;
        let at_rest = !working && !waiting;
        let rested = first && at_rest && !turned && rests(&shown);
        let read = match at_rest && (first || turned || awaited || reported.failed) {
            true => failure_it_stands_on(&self.log).await,
            false => Ok(None),
        };
        let is_shown = match &read {
            Ok(failure) => {
                session
                    .failure
                    .as_ref()
                    .map(attn_protocol::ChatFailureKind::as_str)
                    == failure.map(|kind| kind.as_str())
            }
            Err(_) => true,
        };
        let failure = read.unwrap_or_default();
        if rested && is_shown && !awaited {
            (reported.position, reported.background) = (position, background);
            reported.failed = session.failure.is_some();
            return;
        }
        let same = working == reported.working
            && waiting == reported.waiting
            && background == reported.background;
        let recovered = at_rest && reported.failed && failure.is_none();
        let stands = reported.failed && failure.is_some();
        if !first && !awaited && same && !recovered && (position == reported.position || !turned) {
            return;
        }
        let background_ended = reported.background && !background && !turned;
        let restates = first
            && match (waiting, working) {
                (true, _) => shown == attn_protocol::SessionState::PendingApproval,
                (_, true) => shown == attn_protocol::SessionState::Working,
                _ => false,
            };
        let last = self.last_turn(&reported).await;
        let turn = match restates {
            true => position as u64,
            false => next_turn(last, position),
        };
        *reported = Reported {
            position,
            working,
            waiting,
            background,
            turn: last.max(turn),
            failed: failure.is_some(),
            ..*reported
        };
        let mut event = TurnEvent {
            turn: api::Turn::Ended,
            epoch: self.epoch().into(),
            seq: turn,
            silent: (rested || recovered || stands || awaited) && !turned,
            failure,
            ..TurnEvent::default()
        };
        if at_rest {
            let judged = reported.judged;
            reported.judged = self.log.last_end().await.unwrap_or(judged);
            if failure.is_none() {
                event.unprompted = ran_unprompted(&self.log, judged).await.unwrap_or_default();
            }
        }
        if waiting {
            event.turn = api::Turn::Approval;
        } else if working {
            event.turn = api::Turn::Running;
        } else if background_ended {
            event.stop = Some(Stop {
                left: Some(Left::default()),
                ..Stop::default()
            });
        } else {
            if !rested && (turned || background) {
                self.tell_run_end(&mut event, &mut reported, head, turned)
                    .await;
            }
            if failure.is_some() {
                (event.turn, event.stop) = (api::Turn::Failed, None);
            }
        }
        let from = Reporter::Session(self.id.clone());
        host.events().turn(&from, host.clock().wall(), event).await;
        if !working {
            pausepoint::at(points::CHAT_RUN_END_REPORTED).await;
        }
    }

    async fn tell_run_end(
        &self,
        event: &mut TurnEvent,
        reported: &mut Reported,
        head: &Head,
        turned: bool,
    ) {
        let Ok(last) = last_run(&self.log, false).await else {
            return;
        };
        let ended_at = last.end.as_ref().map_or(0, |ended| ended.seq);
        let rested = std::mem::replace(&mut reported.rested, ended_at);
        let Ok(unseen) = self.log.shown_end_after(rested).await else {
            return;
        };
        let Some(ended) = last.end else {
            return;
        };
        let outcome = ended.end.outcome;
        if turned && (outcome == Outcome::FAILED || ended.end.not_started) {
            event.turn = api::Turn::Failed;
        } else if reported.background && outcome.completed() {
            let answered = outcome == Outcome::ANSWERED;
            event.said = answered.then_some(last.said);
            event.stop = Some(Stop {
                left: Some(Left {
                    running: background_work(&head.background),
                    ..Left::default()
                }),
                yielded: true,
                classifies: answered,
            });
        } else if turned && outcome == Outcome::NO_REPLY {
            event.silent = !unseen;
        }
    }

    pub(super) async fn sync_pick_failure(&self) {
        let mut reported = self.reported.lock().await;
        let Ok(head) = self.log.head().await else {
            return;
        };
        let kind = head.pick_failure.as_ref().map(|failure| failure.kind);
        let needs_report = match reported.pick_failure {
            Some(shown) => shown != kind,
            None => {
                let shown = self
                    .host()
                    .sessions()
                    .get(self.id.as_str())
                    .await
                    .and_then(|s| s.pick_failure);
                shown.as_ref().map(attn_protocol::ChatFailureKind::as_str)
                    != kind.map(FailureKind::as_str)
            }
        };
        if needs_report {
            pausepoint::at(points::CHAT_PICK_FAILURE_REPORT).await;
            self.host()
                .events()
                .pick_failure(self.id.as_str(), kind)
                .await;
        }
        reported.pick_failure = Some(kind);
    }

    /// Reports a chat that a launch or a start left with nothing to do. The session waits to hear of that, also when nothing
    /// changed. While the agent works or no step has read of it yet, its next report is the one.
    async fn report_started(&self) -> Result<(), Error> {
        let has_agent = self.has_agent().await;
        let at_rest = {
            let mut reported = self.reported.lock().await;
            reported.is_awaited = true;
            !reported.working && !reported.waiting && (reported.position > 0 || !has_agent)
        };
        if at_rest {
            let head = self.log.head().await?;
            self.report(&head, false, false, false).await;
        }
        Ok(())
    }

    /// Reports a run as failed that the log cannot say so of, because it cannot be read. The agent is still the chat's.
    async fn report_paused(&self, why: &Error) {
        let mut reported = self.reported.lock().await;
        let told_of_work = reported.working || reported.waiting || reported.background;
        let first = reported.position == 0;
        if !told_of_work && (!first || rests(&self.shown_state().await)) {
            reported.failed |= first;
            return;
        }
        let turn = next_turn(self.last_turn(&reported).await, reported.position);
        *reported = Reported {
            turn,
            working: false,
            waiting: false,
            background: false,
            failed: true,
            ..*reported
        };
        self.h.report_failed(self.id.as_str(), turn, why).await;
    }

    /// Whether the chat is shown as failed, by this daemon or, until this one has reported of it, by the one before.
    async fn is_shown_as_failed(&self) -> bool {
        let reported = self.reported.lock().await;
        if reported.failed || reported.position > 0 {
            return reported.failed;
        }
        let session = self.host().sessions().get(self.id.as_str()).await;
        session.is_some_and(|session| rests(&session.state) && session.failure.is_some())
    }

    async fn shown_state(&self) -> attn_protocol::SessionState {
        let session = self.host().sessions().get(self.id.as_str()).await;
        session.map(|session| session.state).unwrap_or_default()
    }

    async fn last_turn(&self, reported: &Reported) -> u64 {
        match reported.turn {
            0 => {
                let sessions = self.host().sessions();
                sessions.last_turn(self.id.as_str(), self.epoch()).await
            }
            last => last,
        }
    }

    async fn compaction(&self, open: bool) {
        let mut reported = self.reported.lock().await;
        if open == reported.compacting {
            return;
        }
        reported.compacting = open;
        let from = Reporter::Session(self.id.clone());
        let events = self.host().events();
        events.compacting(&from, open, COMPACTION_TRIGGER).await;
    }

    async fn is_a_bots(&self) -> bool {
        let session = self.host().sessions().get(self.id.as_str()).await;
        session.is_some_and(|session| session.bot.is_some())
    }

    /// Whether the chat can go on from an earlier message. A bot's own chat and those of its routines only go on from their end.
    async fn keeps_branches(&self) -> bool {
        !self.runs_a_bot().await
    }

    async fn runs_a_bot(&self) -> bool {
        !self.bot_tools().await.is_empty()
    }

    /// Which of attn's tools for bots the chat has.
    pub(crate) async fn bot_tools(&self) -> Vec<&'static str> {
        let session = self.host().sessions().get(self.id.as_str()).await;
        match session {
            Some(session) if session.bot.is_some() => [&BOT_TOOLS[..], &BOT_CHAT_TOOLS].concat(),
            Some(session) if session.routine.is_some() => BOT_TOOLS.to_vec(),
            _ => Vec::new(),
        }
    }

    /// The number of the stop that the agent has not been told of, or 0.
    async fn stopping(&self) -> u64 {
        let state = self.state.lock().await;
        match state.stop_asked > state.stop_sent {
            true => state.stop_asked,
            false => 0,
        }
    }

    async fn stopped(&self, asked: u64) {
        let mut state = self.state.lock().await;
        state.stop_sent = state.stop_sent.max(asked);
    }

    /// When the person stopped the chat, while that still holds back what is not theirs.
    fn holding(&self, head: &Head, the_persons: bool) -> Option<SystemTime> {
        if head.stopped_at == 0 || the_persons {
            return None;
        }
        let at = at_millis(head.stopped_at);
        let since = self.host().clock().now().duration_since(at);
        since.map_or(true, |since| since < STOP_HOLD).then_some(at)
    }

    fn start_refusal(&self) -> Option<String> {
        self.start_refused.lock().clone()
    }

    fn set_start_refusal(&self, reason: String) {
        *self.start_refused.lock() = Some(reason);
    }

    fn clear_start_refusal(&self) {
        *self.start_refused.lock() = None;
    }

    async fn settle_rings_on_remove(self: &Arc<Self>) {
        let mut unwritten = Vec::new();
        loop {
            let stored = match self.log.stored().await {
                Ok(stored) => stored,
                Err(err) => {
                    self.logf(&format!("read stored inputs before remove: {err}"));
                    break;
                }
            };
            let rings = stored.into_iter().filter(|input| input.ring.is_some());
            let rings: Vec<Input> = rings.collect();
            if rings.is_empty() {
                break;
            }
            let withdraw = rings.iter().map(|ring| moved(ring, InputState::WITHDRAWN));
            let batch = Batch {
                inputs: withdraw.collect(),
                ..Batch::default()
            };
            match self.log.commit(batch).await {
                Err(err) if cause::<Conflict>(&*err).is_some() => continue,
                Err(err) => {
                    self.logf(&format!("withdraw stored rings before remove: {err}"));
                    unwritten = rings;
                }
                Ok(_) => {}
            }
            break;
        }
        self.return_unread().await;
        for ring in unwritten {
            self.settle_ring(ring).await;
        }
    }

    /// Tells the daemon of what no agent read: the inbox gets its rings back, and the person their words.
    async fn return_unread(self: &Arc<Self>) {
        match self.log.unsettled_rings().await {
            Err(err) => self.logf(&format!("read unsettled rings: {err}")),
            Ok(unsettled) => {
                for ring in unsettled {
                    self.settle_ring(ring).await;
                }
            }
        }
        self.return_words().await;
    }

    /// Gives the person the words that they do not have back yet.
    async fn return_words(self: &Arc<Self>) {
        match self.log.owed_words().await {
            Err(err) => self.logf(&format!("read the words to give back: {err}")),
            Ok(owed) => self.give_words_back(owed).await,
        }
    }

    async fn settle_ring(self: &Arc<Self>, input: Input) {
        let Input {
            id,
            ring: Some(ring),
            ..
        } = input
        else {
            return;
        };
        if !self.draining.lock().insert(id.clone()) {
            return;
        }
        let (done, told) = told();
        let events = self.host().events();
        events.settled(&id, ring, false, None, done).await;
        self.settle_once(told, vec![id], InputChange::SettleRing)
            .await;
    }

    async fn give_words_back(self: &Arc<Self>, mut owed: Vec<Input>) {
        {
            let mut draining = self.draining.lock();
            owed.retain(|input| draining.insert(input.id.clone()));
        }
        if owed.is_empty() {
            return;
        }
        let ids = owed.iter().map(|input| input.id.clone()).collect();
        let messages = owed.into_iter().map(|input| ChatUnreadMessage {
            id: input.id,
            text: match input.shown.is_empty() {
                true => input.text,
                false => input.shown,
            },
            pictures: Some(input.pictures).filter(|pictures| !pictures.is_empty()),
        });
        let (done, told) = told();
        let events = self.host().events();
        events
            .unread(self.id.as_str(), messages.collect(), done)
            .await;
        self.settle_once(told, ids, InputChange::WordsBack).await;
    }

    /// Notes that the inputs are settled, once the daemon says so. Those that it did not take stay owed.
    async fn settle_once(
        self: &Arc<Self>,
        mut told: oneshot::Receiver<()>,
        ids: Vec<String>,
        change: fn(String) -> InputChange,
    ) {
        match told.try_recv() {
            Ok(()) => self.settled(ids, change).await,
            Err(oneshot::error::TryRecvError::Closed) => self.drained(&ids),
            Err(oneshot::error::TryRecvError::Empty) => {
                let chat = self.clone();
                self.host().life().go("chatUnread", async move {
                    let ctx = chat.host().life().ctx();
                    match ctx.wait(told).await {
                        Ok(Ok(())) => chat.settled(ids, change).await,
                        _ => chat.drained(&ids),
                    }
                });
            }
        }
    }

    async fn settled(&self, ids: Vec<String>, change: fn(String) -> InputChange) {
        if self.host().life().ctx().err().is_none() {
            let batch = Batch {
                inputs: ids.iter().cloned().map(change).collect(),
                ..Batch::default()
            };
            if let Err(err) = self.log.commit(batch).await {
                self.logf(&format!("mark inputs {} settled: {err}", ids.join(", ")));
            }
        }
        self.drained(&ids);
    }

    fn drained(&self, ids: &[String]) {
        let mut draining = self.draining.lock();
        for id in ids {
            draining.remove(id);
        }
    }

    async fn run_working(self: &Arc<Self>, ctx: &CancelCtx) -> Result<bool, Error> {
        Ok(run_open(&self.log).await? || self.mapper().working(ctx).await?)
    }

    async fn took_as(self: &Arc<Self>, ctx: &CancelCtx, turn: TurnUse) -> Result<TurnUse, Error> {
        match turn {
            TurnUse::Queue => Ok(TurnUse::Queue),
            TurnUse::Steer => {
                let joins = self.mapper().steers(ctx).await?;
                Ok(match joins && !self.compacts_alone().await? {
                    true => TurnUse::Steer,
                    false => TurnUse::Queue,
                })
            }
            TurnUse::Interrupt => {
                let running = self.run_working(ctx).await?;
                let stored = self.log.stored().await?;
                Ok(match running && first_interrupt(&stored).is_none() {
                    true => TurnUse::Interrupt,
                    false => TurnUse::Queue,
                })
            }
        }
    }

    async fn compacts_alone(&self) -> Result<bool, Error> {
        let newest = self.log.page(0, 1).await?;
        let Some(Data::Notice(notice)) = newest.entries.first().map(|entry| &*entry.data) else {
            return Ok(false);
        };
        let full = notice.compaction.as_ref();
        let full = full.is_some_and(|compaction| compaction.trigger == CompactTrigger::FULL);
        Ok(notice.compacting() && !full)
    }

    async fn interrupt(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: &str,
        target: Option<&ChatStopTarget>,
    ) -> Result<(), Error> {
        self.beside.drop_question(STOPPED);
        let stop = match request.is_empty() {
            true => pick_id("stop"),
            false => format!("stop/{request}"),
        };
        loop {
            if let Some(existing) = self.log.request(request).await? {
                return existing.into_result();
            }
            let turned_at = self.log.head().await?.turned_at;
            let conversation = timeline::conversation(self.id.as_str(), turned_at);
            if target.is_some_and(|target| target.conversation != conversation) {
                return self
                    .refuse_request(request, RequestCommand::Stop, StopTargetOver.into())
                    .await;
            }
            let inputs = self.log.stored().await?;
            let running = self.run_working(ctx).await?;
            if target.is_none() {
                if !running && inputs.is_empty() {
                    return self.done_request(request, RequestCommand::Stop).await;
                }
                self.state.lock().await.stop_asked += 1;
            }
            let now = self.now();
            let compacts: Vec<&Input> = inputs
                .iter()
                .filter(|input| !input.compact.is_empty())
                .collect();
            let notice = Notice {
                event: NoticeEvent::INTERRUPTED,
                author: Some(self.h.person().await),
                request_id: request.into(),
                at: now,
                ..Notice::default()
            };
            let withdraw = inputs
                .iter()
                .map(|input| moved(input, InputState::WITHDRAWN));
            let admit = (!request.is_empty()).then(|| match running {
                true => AdmitRequest::pending(request, RequestCommand::Stop),
                false => AdmitRequest::done(request, RequestCommand::Stop),
            });
            let batch = Batch {
                inputs: withdraw.collect(),
                entries: vec![Change::Add(Add {
                    id: stop.clone(),
                    data: Data::Notice(notice),
                })],
                cancel_holds: true,
                stopped_at: Some(now),
                running: target.map(|target| target.entry),
                request: admit,
                ..Batch::default()
            };
            let (_, outcome) = match self.commit_request(self.host().life().ctx(), batch).await {
                Err(err) if cause::<NotRunning>(&*err).is_some() => {
                    return self
                        .refuse_request(request, RequestCommand::Stop, StopTargetOver.into())
                        .await;
                }
                Err(err) if cause::<Conflict>(&*err).is_some() => continue,
                Err(err) => return Err(err),
                Ok(committed) => committed,
            };
            if outcome.is_existing() {
                return outcome.request().into_result();
            }
            self.asked.notify_waiters();
            self.return_unread().await;
            for compact in compacts {
                self.compaction_failed(&compact.id, "stopped").await;
            }
            return Ok(());
        }
    }

    async fn compaction_failed(&self, input: &str, why: &str) {
        let failed = api::Compaction {
            input: input.into(),
            result: CompactionResult::Failed,
            reason: why.into(),
            ..api::Compaction::default()
        };
        self.host()
            .events()
            .compaction(self.id.as_str(), failed)
            .await;
    }

    /// Returns once the log has all that the chat's agent wrote before the call. An agent's output and its calls of attn's
    /// tools come by two ways, so what it calls about can be on its way still.
    async fn hear(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        let head = self.log.head().await?;
        let Some(agent) = self
            .open_agent(ctx, head.open_journal().unwrap_or_default())
            .await?
        else {
            return Ok(());
        };
        let Some(written) = agent.flush_output(ctx).await? else {
            return Ok(());
        };
        pausepoint::at(points::CHAT_HEARING).await;
        let journal = agent.journal();
        loop {
            let head = self.log.head().await?;
            let has_all = head.journal.host == journal && head.journal.offset >= written;
            if has_all || head.open_journal() != Some(&journal) {
                return Ok(());
            }
            self.log.wait(ctx, head.position).await?;
        }
    }

    async fn place(self: &Arc<Self>, ctx: &CancelCtx, card: api::Card) -> Result<String, Error> {
        let id = match card.key.is_empty() {
            true => [CARD_ENTRY, &random_text()].concat(),
            false => [CARD_ENTRY, &card.key].concat(),
        };
        if !card.key.is_empty() && self.log.entry(&id).await?.is_some() {
            return Ok(id);
        }
        if card.by_agent
            && let Err(err) = self.hear(ctx).await
        {
            self.logf(&format!("read its agent's output before a card: {err}"));
        }
        let placed = chatlog::Card {
            module: card.module,
            screen: card.screen,
            subject: card.subject,
            text: card.text,
            by_agent: card.by_agent,
            at: self.now(),
            ..chatlog::Card::default()
        };
        let batch = Batch {
            entries: vec![Change::Place {
                id: id.clone(),
                card: placed,
            }],
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(id)
    }

    /// Whether the message stands alone, because no run was open.
    async fn send(self: &Arc<Self>, ctx: &CancelCtx, text: String) -> Result<bool, Error> {
        if let Err(err) = self.hear(ctx).await {
            self.logf(&format!("read its agent's output before a message: {err}"));
        }
        let key = random_text();
        let sent = Batch {
            entries: vec![Change::Send {
                key: key.clone(),
                said: chatlog::Assistant {
                    text,
                    sent: true,
                    at: self.now(),
                },
            }],
            ..Batch::default()
        };
        self.log.commit(sent).await?;
        let Some(end) = self.log.entry(&sent_alone_end(&key)).await? else {
            return Ok(false);
        };
        let mut reported = self.reported.lock().await;
        reported.rested = reported.rested.max(end.seq);
        Ok(true)
    }

    async fn react(self: &Arc<Self>, ctx: &CancelCtx, emoji: String) -> Result<(), Error> {
        if let Err(err) = self.hear(ctx).await {
            self.logf(&format!("read its agent's output before a reaction: {err}"));
        }
        let batch = Batch {
            entries: vec![Change::React(emoji)],
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(())
    }

    /// Commits the batch unless who asked for it has stopped waiting, or the daemon stops. What the batch says can come
    /// from work that was given up with it.
    async fn commit(&self, ctx: &CancelCtx, batch: Batch) -> Result<Head, Error> {
        if let Some(ended) = ctx.err() {
            return Err(ended.into());
        }
        let allowed = self.allowed_in(&batch);
        let head = self.log.commit(batch).await?;
        self.forget_allowed(&allowed);
        Ok(head)
    }

    async fn commit_request(
        &self,
        ctx: &CancelCtx,
        batch: Batch,
    ) -> Result<(Head, RequestOutcome), Error> {
        if let Some(ended) = ctx.err() {
            return Err(ended.into());
        }
        let allowed = self.allowed_in(&batch);
        let committed = self.log.commit_request(batch).await?;
        self.forget_allowed(&allowed);
        Ok(committed)
    }

    async fn record_request(&self, admit: AdmitRequest) -> Result<StoredRequest, Error> {
        self.log.record_request(admit).await
    }

    pub(super) async fn done_request(
        &self,
        request: &str,
        command: RequestCommand,
    ) -> Result<(), Error> {
        if request.is_empty() {
            return Ok(());
        }
        self.record_request(AdmitRequest::done(request, command))
            .await?
            .into_result()
    }

    pub(super) async fn refuse_request_kind(
        &self,
        request: &str,
        command: RequestCommand,
        kind: FailureKind,
        err: Error,
    ) -> Result<(), Error> {
        if request.is_empty() || is_storage_failure(&err) {
            return Err(err);
        }
        self.record_request(AdmitRequest::refused(
            request,
            command,
            Failure::from_error(&err, kind),
        ))
        .await?
        .into_result()
    }

    pub(super) async fn refuse_request(
        &self,
        request: &str,
        command: RequestCommand,
        err: Error,
    ) -> Result<(), Error> {
        self.refuse_request_kind(request, command, FailureKind::Unknown, err)
            .await
    }

    /// The inputs of the batch that the person sends in spite of a warning.
    fn allowed_in(&self, batch: &Batch) -> Vec<String> {
        let moved = batch.inputs.iter().filter_map(|change| match change {
            InputChange::Move(moved) if self.sends_anyway(&moved.id) => Some(moved.id.clone()),
            _ => None,
        });
        moved.collect()
    }

    /// Starts an agent for what the chat holds, or shows in the chat why none could start. What the chat holds waits for
    /// the next start when this one was given up.
    async fn serve(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        self.serve_in_turn(ctx, None).await
    }

    async fn serve_stored(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        self.serve_for(ctx, None, true).await
    }

    async fn serve_in_turn(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        turn: Option<PickTurn>,
    ) -> Result<(), Error> {
        self.serve_for(ctx, turn, false).await
    }

    async fn serve_for(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        turn: Option<PickTurn>,
        need_stored: bool,
    ) -> Result<(), Error> {
        let started = self
            .start_batch(ctx, None, Batch::default(), turn, need_stored)
            .await;
        if let Err(reason) = &started {
            self.logf(&format!("start its agent: {reason}"));
            if ctx.err().is_some() {
                return started;
            }
            self.fail_to_start(reason).await;
        }
        started
    }

    async fn fail_to_start(self: &Arc<Self>, reason: &Error) {
        let failure = Failure::from_error(reason, FailureKind::NotStarted);
        if let Err(err) = self.show_not_started(failure).await {
            self.logf(&format!("show that its agent could not start: {err}"));
        }
    }

    async fn show_not_started(self: &Arc<Self>, failure: Failure) -> Result<(), Error> {
        let stored = self.log.due().await?;
        let has_agent = self.log.head().await?.open_journal().is_some();
        if has_agent && self.run_working(self.host().life().ctx()).await? {
            return Ok(());
        }
        let open = run_open(&self.log).await?;
        let compaction = match has_agent {
            true => None,
            false => open_compaction(&self.log).await?,
        };
        if !open && compaction.is_none() && stored.is_empty() {
            return Ok(());
        }
        let head = self.log.head().await?;
        if let Some(journal) = head.open_journal() {
            let ctx = self.host().life().ctx();
            self.h
                .transport_of(&head.harness)
                .fence(ctx, self, journal)
                .await?;
        }
        let end = not_started(self.h.id(), &head, failure);
        let message = end.why();
        let compacted = input_of(compaction.as_ref()).to_string();
        let mut entries = Vec::new();
        if let Some(compaction) = &compaction {
            entries.push(compaction.failed(&message));
        }
        if open || !compacted.is_empty() {
            let mut cut = End {
                harness: end.harness.clone(),
                at: self.now(),
                ..End::default()
            };
            if open {
                (cut.outcome, cut.not_started) = (Outcome::CUT_SHORT, true);
                cut.failure.clone_from(&end.failure);
            } else {
                cut.outcome = Outcome::ANSWERED;
            }
            entries.push(Change::Add(Add {
                id: format!("end/after/{}", head.journal.host),
                data: Data::End(cut),
            }));
        }
        let (inputs, given_back) = unsent(&stored, &end, self.now());
        entries.extend(given_back);
        let batch = Batch {
            inputs,
            entries,
            ..Batch::default()
        };
        let head = self.commit(self.host().life().ctx(), batch).await?;
        if stored.iter().any(|input| input.ring.is_some()) {
            self.set_start_refusal(message.clone());
        }
        self.return_unread().await;
        self.compaction(false).await;
        if open || !compacted.is_empty() || has_work(&stored) {
            self.report(&head, false, true, false).await;
        }
        let asked = stored.iter().filter(|input| !input.compact.is_empty());
        let failed = std::iter::once(&compacted).chain(asked.map(|input| &input.id));
        for input in failed.filter(|input| !input.is_empty()) {
            self.compaction_failed(input, &message).await;
        }
        Ok(())
    }

    /// Shows at the entry that the chat's agent did not start, with no words waiting for it.
    async fn show_start_failed(
        &self,
        ctx: &CancelCtx,
        id: &str,
        reason: &Error,
        request: Option<AdmitRequest>,
    ) -> Result<(), Error> {
        self.logf(&format!("start its agent: {reason}"));
        let failure = Failure::from_error(reason, FailureKind::NotStarted);
        let end = End {
            at: self.now(),
            ..not_started(self.h.id(), &self.log.head().await?, failure)
        };
        let (shown, id, data) = (self.log.entry(id).await?, id.to_string(), Data::End(end));
        let entry = match shown {
            Some(_) => Change::Set { id, data },
            None => Change::Add(Add { id, data }),
        };
        let batch = Batch {
            entries: vec![entry],
            request,
            ..Batch::default()
        };
        let head = self.commit(ctx, batch).await?;
        self.report(&head, false, true, false).await;
        Ok(())
    }

    /// Starts the agent that did not start at the failed entry, which no words waited for.
    async fn start_again(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        failed: &str,
        notice: Change,
        request: &str,
    ) -> Result<(), Error> {
        self.beside.drop_question(GOT_MESSAGE);
        let extra = Batch {
            entries: vec![notice],
            stopped_at: Some(0),
            request: (!request.is_empty())
                .then(|| AdmitRequest::done(request, RequestCommand::Continue)),
            ..Batch::default()
        };
        match self.start_batch(ctx, None, extra, None, false).await {
            Ok(()) => self.report_started().await,
            Err(err) if cause::<Conflict>(&*err).is_some() => {
                self.refuse_request(
                    request,
                    RequestCommand::Continue,
                    "the chat's last run was continued already".into(),
                )
                .await
            }
            Err(reason) => {
                let fail = (!request.is_empty() && !is_storage_failure(&reason)).then(|| {
                    AdmitRequest::failed(
                        request,
                        RequestCommand::Continue,
                        Failure::from_error(&reason, FailureKind::NotStarted),
                    )
                });
                let shown = self.show_start_failed(ctx, failed, &reason, fail).await;
                if let Some(existing) = self.log.request(request).await? {
                    return existing.into_result();
                }
                match shown {
                    Ok(()) => Err(reason),
                    Err(err) => Err(format!("{reason}\n{err}").into()),
                }
            }
        }
    }

    async fn continued(&self, ctx: &CancelCtx, batch: Batch) -> Result<RequestOutcome, Error> {
        self.beside.drop_question(GOT_MESSAGE);
        self.commit_request(ctx, batch)
            .await
            .map(|(_, outcome)| outcome)
            .map_err(|err| {
                if cause::<Conflict>(&*err).is_some() {
                    return "the chat's last run was continued already".into();
                }
                err
            })
    }

    /// Closes the failure. A run that attn lost sight of is still open in the log, so attn reads its agent again.
    async fn dismiss_failure(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: &str,
        target: &str,
    ) -> Result<(), Error> {
        if let Some(existing) = self.log.request(request).await? {
            return existing.into_result();
        }
        if target == "pick" {
            let batch = Batch {
                picks: vec![PickChange::ClearFailure],
                request: (!request.is_empty())
                    .then(|| AdmitRequest::done(request, RequestCommand::DismissFailure)),
                ..Batch::default()
            };
            let (_, outcome) = self.commit_request(ctx, batch).await?;
            if outcome.is_existing() {
                return outcome.request().into_result();
            }
            self.sync_pick_failure().await;
            return Ok(());
        }
        if self.mapper().working(ctx).await? {
            if !request.is_empty() {
                let batch = Batch {
                    request: Some(AdmitRequest::done(request, RequestCommand::DismissFailure)),
                    ..Batch::default()
                };
                let (_, outcome) = self.commit_request(ctx, batch).await?;
                if outcome.is_existing() {
                    return outcome.request().into_result();
                }
            }
            if self.is_shown_as_failed().await {
                let _ = self.serve(ctx).await;
            }
            return Ok(());
        }
        if failure_it_stands_on(&self.log).await?.is_some() {
            let notice = Notice {
                event: NoticeEvent::DISMISSED,
                author: Some(self.h.person().await),
                at: self.now(),
                ..Notice::default()
            };
            let last = last_run(&self.log, true).await?.end;
            let ended = last.map(|ended| ended.id).unwrap_or_default();
            let batch = Batch {
                entries: vec![Change::Add(Add {
                    id: format!("dismiss/{ended}"),
                    data: Data::Notice(notice),
                })],
                request: (!request.is_empty())
                    .then(|| AdmitRequest::done(request, RequestCommand::DismissFailure)),
                ..Batch::default()
            };
            let (_, outcome) = self.commit_request(ctx, batch).await?;
            if outcome.is_existing() {
                return outcome.request().into_result();
            }
        } else {
            self.done_request(request, RequestCommand::DismissFailure)
                .await?;
        }
        self.report_started().await
    }

    async fn resume(self: &Arc<Self>, ctx: &CancelCtx, request: &str) -> Result<(), Error> {
        if let Some(existing) = self.log.request(request).await? {
            return existing.into_result();
        }
        if self.mapper().working(ctx).await? {
            if !self.is_shown_as_failed().await && self.has_agent().await {
                return self
                    .refuse_request(
                        request,
                        RequestCommand::Continue,
                        "the chat is working".into(),
                    )
                    .await;
            }
            if !request.is_empty() {
                let batch = Batch {
                    request: Some(AdmitRequest::done(request, RequestCommand::Continue)),
                    ..Batch::default()
                };
                let (_, outcome) = self.commit_request(ctx, batch).await?;
                if outcome.is_existing() {
                    return outcome.request().into_result();
                }
            }
            let _ = self.serve(ctx).await;
            return Ok(());
        }
        let mut run = last_run(&self.log, true).await?;
        run.leave_rings(&self.log).await?;
        let Some(ended) = run
            .end
            .as_ref()
            .filter(|ended| !ended.end.outcome.completed())
        else {
            return self
                .refuse_request(
                    request,
                    RequestCommand::Continue,
                    "the chat's last run did not end short of an answer".into(),
                )
                .await;
        };
        let head = self.log.head().await?;
        if let Err(err) = self
            .h
            .check_model(ctx, &head.desired, true, api::Voice::User)
            .await
        {
            return self
                .refuse_request(request, RequestCommand::Continue, err)
                .await;
        }
        let speech = self.log.speech_before(ended.seq).await?;
        let id = format!("{CONTINUING_INPUT}{}", ended.id);
        let notice = Notice {
            event: NoticeEvent::CONTINUED,
            author: Some(self.h.person().await),
            by_attn: speech.by_attn(),
            at: self.now(),
            ..Notice::default()
        };
        let notice = Change::Add(Add {
            id: id.clone(),
            data: Data::Notice(notice),
        });
        let was_unsent = ended.end.stop_reason == STOP_UNSENT;
        if was_unsent && run.prompt.is_empty() {
            self.clear_start_refusal();
            return self.start_again(ctx, &ended.id, notice, request).await;
        }
        let inputs = match was_unsent {
            true => run.resend(&id),
            false => vec![Input {
                id,
                author: attn_author(),
                turn: TurnUse::Steer,
                text: run.facts(&ended.end),
                from: Some(from_attn()),
                ..Input::default()
            }],
        };
        let allowed: Vec<String> = inputs.iter().map(|input| input.id.clone()).collect();
        let batch = Batch {
            inputs: vec![InputChange::TakeFirst(inputs)],
            entries: vec![notice],
            stopped_at: Some(0),
            request: (!request.is_empty())
                .then(|| AdmitRequest::done(request, RequestCommand::Continue)),
            ..Batch::default()
        };
        self.allow(&allowed);
        let outcome = match self.continued(ctx, batch).await {
            Ok(outcome) => outcome,
            Err(why) => {
                self.forget_allowed(&allowed);
                return self
                    .refuse_request(request, RequestCommand::Continue, why)
                    .await;
            }
        };
        if outcome.is_existing() {
            self.forget_allowed(&allowed);
            return outcome.request().into_result();
        }
        self.clear_start_refusal();
        let _ = self.serve(ctx).await;
        Ok(())
    }

    async fn approve(
        &self,
        ctx: &CancelCtx,
        request: &str,
        call: &str,
        approval: api::Approval,
    ) -> Result<(), Error> {
        if let Some(existing) = self.log.request(request).await? {
            return existing.into_result();
        }
        let (choice, keeps) = match approval.choice {
            api::ApprovalChoice::Now => (ApprovalChoice::NOW, false),
            api::ApprovalChoice::Session => (ApprovalChoice::SESSION, true),
            api::ApprovalChoice::Always => (ApprovalChoice::ALWAYS, true),
            api::ApprovalChoice::Refuse => (ApprovalChoice::REFUSE, false),
        };
        let mut answer = Answer {
            call: call.into(),
            choice,
            words: approval.words,
            rule: None,
        };
        loop {
            let held = self.log.held().await?;
            let hold = held.iter().find(|hold| hold.call == call);
            if hold.is_none_or(|hold| !hold.answer.choice.is_empty()) {
                return match self.answered(call, &answer.choice).await {
                    Ok(()) if !request.is_empty() => self
                        .record_request(AdmitRequest::done(request, RequestCommand::Approve))
                        .await?
                        .into_result(),
                    Ok(()) => Ok(()),
                    Err(err) => {
                        self.refuse_request(request, RequestCommand::Approve, err)
                            .await
                    }
                };
            }
            if answer.rule.is_none() && keeps {
                let scope = approval.choice.to_string();
                let rule = match self.keep_rule(ctx, call, &scope, &approval.patterns).await {
                    Ok(rule) => rule,
                    Err(err) => {
                        return self
                            .refuse_request(request, RequestCommand::Approve, err)
                            .await;
                    }
                };
                answer.rule = Some(rule);
            }
            let batch = Batch {
                answers: vec![answer.clone()],
                request: (!request.is_empty())
                    .then(|| AdmitRequest::done(request, RequestCommand::Approve)),
                ..Batch::default()
            };
            match self.log.commit_request(batch).await {
                Err(err) if cause::<Conflict>(&*err).is_some() => {}
                Err(err) => return Err(err),
                Ok((_, outcome)) => {
                    if !outcome.is_existing() {
                        self.asked.notify_waiters();
                    }
                    return outcome.request().into_result();
                }
            }
        }
    }

    async fn approval_of(&self, call: &str) -> Result<Option<Approval>, Error> {
        let entry = self.log.entry(call).await?;
        Ok(entry.and_then(|entry| match &*entry.data {
            Data::Call(call) => call.approval.clone(),
            _ => None,
        }))
    }

    async fn keep_rule(
        &self,
        ctx: &CancelCtx,
        call: &str,
        scope: &str,
        patterns: &[String],
    ) -> Result<ApprovalRule, Error> {
        let waits = self.approval_of(call).await?;
        let waits = waits.filter(|approval| approval.state == ApprovalState::WAITING);
        let approval = waits.ok_or_else(|| format!("call {call} waits on no answer"))?;
        if !offers(&approval, patterns) {
            let patterns: Vec<String> = patterns.iter().map(|pattern| quote(pattern)).collect();
            let patterns = patterns.join(" ");
            return Err(format!("the card for call {call} offers no choice [{patterns}]").into());
        }
        let rules = self.host().approval_rules();
        let made = rules
            .keep(ctx, self.id.as_str(), scope, &approval.tool, patterns)
            .await?;
        let first = made.into_iter().next();
        Ok(first.ok_or("attn kept no rule for the answer")?)
    }

    /// Takes an answer that the call has already, and refuses another one.
    async fn answered(&self, call: &str, choice: &ApprovalChoice) -> Result<(), Error> {
        let held = self.log.held().await?;
        let hold = held.iter().find(|hold| hold.call == call);
        if hold.is_some_and(|hold| hold.answer.choice == *choice) {
            return Ok(());
        }
        let approval = self.approval_of(call).await?;
        match approval.is_some_and(|approval| approval.choice == *choice) {
            true => Ok(()),
            false => Err(format!("call {call} waits on no answer").into()),
        }
    }
}

impl Chat {
    /// Gives what the work came to. A daemon that stops waits for work that has begun, and leaves the task as it is, for the
    /// next one to go on with.
    async fn unless_stopped(
        &self,
        work: impl Future<Output = Result<(), Error>>,
    ) -> Result<(), Error> {
        let life = self.host().life();
        match life.run("chatTask", work).await {
            Some(done) if life.ctx().err().is_none() => done,
            _ => std::future::pending().await,
        }
    }
}

impl AgentWork for Chat {
    fn drain(self: Arc<Self>, step: TaskStep) -> BoxFuture<Result<(), Error>> {
        Box::pin(async move {
            let ctx = self.host().life().ctx();
            self.unless_stopped(self.take_step(ctx, step)).await
        })
    }

    fn start(self: Arc<Self>, agent: String, step: TaskStep) -> BoxFuture<Result<(), Error>> {
        Box::pin(async move {
            let ctx = self.host().life().ctx();
            self.unless_stopped(self.start_agent(ctx, agent, step))
                .await
        })
    }

    fn go_back(self: Arc<Self>, input: String, step: TaskStep) -> BoxFuture<Result<(), Error>> {
        Box::pin(async move {
            let ctx = self.host().life().ctx();
            self.unless_stopped(self.step_back(ctx, &input, step)).await
        })
    }

    fn switch(self: Arc<Self>, to: String, step: TaskStep) -> BoxFuture<Result<(), Error>> {
        Box::pin(async move {
            let ctx = self.host().life().ctx();
            self.unless_stopped(self.step_switch(ctx, &to, step)).await
        })
    }

    fn stop(self: Arc<Self>, journal: String) -> BoxFuture<Result<(), Error>> {
        Box::pin(async move {
            let ctx = self.host().life().ctx();
            self.unless_stopped(self.stop_on_host(ctx, &journal)).await
        })
    }
}
