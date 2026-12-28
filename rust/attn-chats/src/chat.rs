//! A chat between the user and an agent program that attn runs without a terminal. The chat's log holds all of it. An
//! agent's host keeps what the agent wrote until the log has it, so a daemon that stops at any point goes on from there.

mod adapter;
mod beside;
mod calls;
mod catchup;
mod checkout;
mod compaction;
mod conn;
mod connections;
mod goback;
mod harness;
mod idle;
mod instructions;
mod journal;
mod model;
mod permission;
mod pictures;
mod program;
mod pump;
mod reconcile;
mod resume;
mod sign_in;
mod spent;
mod switch;
mod tail;
#[cfg(test)]
mod tests;
mod tools;
mod transcript;
mod turn;
mod words;

pub use adapter::*;
pub use beside::Question;
pub use calls::*;
pub use catchup::*;
pub use compaction::*;
pub use conn::*;
pub(crate) use connections::{Connections, Snapshot};
pub use harness::*;
pub use journal::*;
pub use pictures::*;
pub use program::*;
pub use pump::*;
pub use reconcile::*;
pub use sign_in::*;
pub use tail::*;
pub use tools::*;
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
    self, Add, Answer, Approval, ApprovalChoice, ApprovalState, Author, BackgroundTask, Batch,
    CARD_ENTRY, Change, CompactTrigger, Conflict, Data, End, Failure, FailureKind, Head, Input,
    InputChange, InputState, Mark, Move, NotRunning, Notice, NoticeEvent, Outcome, Withdrawn,
    is_storage_failure, sent_alone_end,
};
use attn_harness::harness::{
    self as api, CHAT_IDLE_TIMER, CHAT_RETRY_TIMER, CompactionResult, Host, LaunchRequest, Left,
    Reporter, STOP_HOLD, SessionID, Stop, StopTargetOver, TurnEvent, TurnUse,
};
use attn_harness::{Error, cause, timeline};
use attn_protocol::{ApprovalRule, ChatFrom, ChatStopTarget};
use attn_ptyhost::harnesshost;
use attn_rt::clock::FuncTimer;
use attn_rt::files::Fs;
use attn_rt::golang::filepath::join;
use attn_rt::golang::quote;
use attn_rt::{BoxFuture, CancelCtx, files, pausepoint, random};
use parking_lot::Mutex as ShortMutex;
use tokio::sync::futures::Notified;
use tokio::sync::{Mutex, Notify, oneshot, watch};

use crate::points;
use beside::{Beside, GOT_MESSAGE, STOPPED};
use idle::CompactTimer;
use model::from_model;
use resume::{last_run, open_compaction, run_open};
use turn::handed;

/// Keeps a journal read or a commit that fails, and fails again at once, from spinning. No healthy chat ever waits it.
const RETRY_AFTER: Duration = Duration::from_secs(1);

/// How often in a row a chat may be cut off from its agent, with nothing new in its log, before attn stops the agent.
/// Receipt (2026-12-27, seed s-4yatr6): the daemon logs of two machines hold no cut-off in 67 runs of 6 chats, so the
/// longest row that a healthy chat came back from is 0.
const RESTART_LIMIT: u32 = 5;

/// How long a chat's agent runs on with nothing to do before it stops. Receipt (2026-12-20): an idle Claude chat's Claude
/// Code 2.1.353 holds 145 MB and spends one 10 ms tick in 30 s, besides Claude Code's own cleanup sweep, 7 to 14 s of CPU
/// once 10 minutes after it starts, which no option turns off. Coming back takes about 0.49 s. On seed s-bp96d3, 77% of
/// 4,915 next prompts in 627 Claude Code sessions came within 15 minutes, each later minute adding under 0.5%.
const IDLE_AFTER: Duration = Duration::from_mins(15);

pub const STOP_UNSENT: &str = "unsent";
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
    start_refused: ShortMutex<Option<String>>,
    beside: Beside,
    /// Told when something is asked of the chat, for a loop that waits because the log or the agent failed.
    asked: Notify,
    /// True once the chat has closed and its harness holds it no more.
    gone: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    agent: Option<Agent>,
    ending: bool,
    again: bool,
    serve_stored: bool,
    closing: bool,
    /// The log stays when the chat closes, because the chat may come back.
    keeps_log: bool,
    idle: bool,
    stop_asked: u64,
    stop_sent: u64,
    resting: Option<(u64, FuncTimer)>,
    rest_gen: u64,
    compact: Option<CompactTimer>,
    compact_gen: u64,
}

impl State {
    /// The agent does not rest any more.
    fn wake(&mut self) {
        if let Some((_, timer)) = self.resting.take() {
            timer.stop();
        }
    }

    fn runs(&self, agent: &Agent) -> bool {
        self.agent.as_ref().is_some_and(|runs| runs.id == agent.id)
    }
}

#[derive(Default)]
struct Reported {
    position: i64,
    /// The newest turn that the session was told of. A failure that the log could not take puts it ahead of the log.
    turn: u64,
    /// The end of the newest run when the chat last came to rest, or when this daemon loaded the chat.
    rested: i64,
    working: bool,
    waiting: bool,
    background: bool,
    compacting: bool,
}

/// How often in a row a chat was cut off from its agent with its log at the same position.
#[derive(Default)]
struct CutOffs {
    position: i64,
    times: u32,
}

impl CutOffs {
    fn count(&mut self, position: i64) -> u32 {
        if position != self.position {
            *self = CutOffs { position, times: 0 };
        }
        self.times += 1;
        self.times
    }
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
        kind: "attn".into(),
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

/// Gives back each stored input, whose run ends as end says.
pub fn unsent(stored: &[Input], end: &End, at: i64) -> (Vec<InputChange>, Vec<Change>) {
    let mut entries = Vec::new();
    let mut add = |id: String, data: Data| entries.push(Change::Add(Add { id, data }));
    for input in stored {
        if !input.compact.is_empty() {
            let failed = Notice {
                event: NoticeEvent::COMPACTION_FAILED,
                compaction: Some(chatlog::Compaction {
                    trigger: input.compact.clone(),
                    message: end.why(),
                    ..chatlog::Compaction::default()
                }),
                at,
                ..Notice::default()
            };
            add(format!("n/unsent/c/{}", input.id), Data::Notice(failed));
            continue;
        }
        let Add { id, data } = handed(input, false, at);
        add(id, data);
        let ended = End { at, ..end.clone() };
        add(format!("end/{}", input.id), Data::End(ended));
    }
    let inputs = stored.iter().map(|input| moved(input, InputState::UNSENT));
    (inputs.collect(), entries)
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

fn rests(state: &str) -> bool {
    state == "idle" || state == "waiting_input"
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
    !batch.inputs.is_empty() || batch.cancel_holds || batch.stopped_at.is_some()
}

impl Chat {
    pub fn id(&self) -> &str {
        &self.id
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

    fn mapper(self: &Arc<Self>) -> Box<dyn Mapper> {
        self.h.mapper_of(self)
    }

    pub(crate) fn logf(&self, line: &str) {
        let line = format!("{}: chat {}: {line}", self.h.id(), self.id);
        self.host().logf(&line);
    }

    fn epoch(&self) -> &str {
        &self.id
    }

    async fn start(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        self.start_batch(ctx, None, Batch::default()).await
    }

    /// Commits the batch and has an agent serve the chat's stored inputs: the one that runs, or a new one.
    async fn start_batch(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        launch: Option<&LaunchRequest>,
        extra: Batch,
    ) -> Result<(), Error> {
        let mut state = self.state.lock().await;
        if state.closing {
            return Err("the chat is closing".into());
        }
        if let Some(agent) = state.agent.clone() {
            state.wake();
            if changes_inputs(&extra) {
                if !extra.inputs.is_empty() {
                    self.sync_desired().await?;
                }
                self.log.commit(extra).await?;
            }
            self.asked.notify_waiters();
            if let Some(launch) = launch {
                let dir = launch.dir.clone();
                if files::outside(move |fs| found(fs, &dir)).await? {
                    self.restart_running(&mut state, agent, true);
                    return Ok(());
                }
            }
            state.again |= state.ending;
            state.serve_stored = true;
            return Ok(());
        }
        let turned = self.go_back(ctx).await?;
        if turned && extra.inputs.is_empty() && self.log.stored().await?.is_empty() {
            return Ok(());
        }
        let head = self.log.head().await?;
        if self.leaves_for(&head).is_some() {
            if changes_inputs(&extra) {
                self.log.commit(extra).await?;
            }
            return self.park(&mut state).await;
        }
        if !self.hold(&head).await? {
            return match extra.inputs.is_empty() {
                true => Ok(()),
                false => Err(self.not_held(&head)),
            };
        }
        let sessions = self.host().sessions();
        sessions.refuse_start(&self.id).await?;
        let head = self.sync_desired().await?;
        let hosts = (self.h.deps().hosts)().await?;
        let mut dir = launch.map(|launch| launch.dir.clone()).unwrap_or_default();
        if dir.is_empty()
            && let Some(session) = sessions.get(&self.id).await
        {
            dir = session.directory;
        }
        let id = format!("{}-{}", self.id, random::hex(4));
        let spawning = Spawning {
            dir,
            agent: id.clone(),
            desired: head.desired,
            desired_gen: head.desired_gen,
            applied: head.applied,
        };
        let credentials = self.h.connections().map(Connections::credentials);
        let spawn = self.mapper().spawn(ctx, spawning).await?;
        let program = spawn.argv.first().cloned().unwrap_or_default();
        let started = harnesshost::Agent {
            id: id.clone(),
            argv: spawn.argv,
            env: spawn.env,
            cwd: spawn.dir,
        };
        let (host, _) = hosts
            .start(ctx, &started)
            .await
            .map_err(|err| doing(format!("start {program}"), err))?;
        let agent = Agent {
            host,
            id,
            credentials,
        };
        let batch = Batch {
            journal: Some(Mark {
                host: agent.journal(),
                offset: 0,
            }),
            out: spawn.out,
            state: spawn.state,
            applied: spawn.applied,
            ..extra
        };
        if let Err(err) = self.log.commit(batch).await {
            let _ = agent
                .host
                .discard(self.host().life().ctx(), &agent.id)
                .await;
            return Err(err);
        }
        state.agent = Some(agent.clone());
        self.host().life().go("chat", self.clone().run(agent));
        Ok(())
    }

    fn run(self: Arc<Self>, agent: Agent) -> BoxFuture<()> {
        Box::pin(async move {
            let life = self.host().life().clone();
            let ctx = life.ctx();
            let mut cut_offs = CutOffs::default();
            loop {
                let mut conn = Conn::new(self.clone(), agent.clone());
                let Err(err) = conn.run(ctx).await else {
                    break;
                };
                if ctx.err().is_some() {
                    return;
                }
                let mut asked = pin!(self.asked.notified());
                asked.as_mut().enable();
                self.logf(&format!("agent {}: {err}", agent.id));
                let head = match is_storage_failure(&err) {
                    true => None,
                    false => self.log.head().await.ok(),
                };
                let Some(head) = head else {
                    if self.pause(ctx, &err, asked).await {
                        continue;
                    }
                    break;
                };
                if cut_offs.count(head.position) >= RESTART_LIMIT {
                    self.expect_nothing_after(&agent).await;
                    self.give_up(ctx, &mut conn, &err).await;
                    break;
                }
                let clock = self.host().clock();
                let mut retry = clock.new_timer(CHAT_RETRY_TIMER, RETRY_AFTER);
                if ctx.wait(retry.fired()).await.is_err() {
                    return;
                }
            }
            if ctx.err().is_none() {
                self.agent_ended(ctx, &agent).await;
            }
        })
    }

    /// Tries again each time that something is asked of the chat, until the agent has ended or the chat closes.
    async fn give_up(&self, ctx: &CancelCtx, conn: &mut Conn, why: &Error) {
        loop {
            let mut asked = pin!(self.asked.notified());
            asked.as_mut().enable();
            let Err(err) = conn.give_up(ctx, &why.to_string()).await else {
                return;
            };
            if ctx.err().is_some() {
                return;
            }
            self.logf(&format!("give up its agent: {err}"));
            if !self.pause(ctx, why, asked).await {
                return;
            }
        }
    }

    /// Forgets what the chat was to do once this agent has ended. What is asked of it from now on counts again.
    async fn expect_nothing_after(&self, agent: &Agent) {
        let mut state = self.state.lock().await;
        if state.runs(agent) {
            state.wake();
            (state.ending, state.again, state.serve_stored) = (false, false, false);
        }
    }

    /// Reports the run as failed, and waits until something is asked of the chat. The agent stays the chat's own meanwhile,
    /// so that no other starts beside it. False when the chat closes.
    async fn pause(&self, ctx: &CancelCtx, why: &Error, asked: Pin<&mut Notified<'_>>) -> bool {
        if self.state.lock().await.closing {
            return false;
        }
        self.beside.drop_question(&why.to_string());
        self.compaction(false).await;
        self.report_paused(why).await;
        let _ = ctx.wait(asked).await;
        true
    }

    async fn agent_ended(self: &Arc<Self>, ctx: &CancelCtx, agent: &Agent) {
        let (again, serves, closing, keeps_log) = {
            let mut state = self.state.lock().await;
            if state.runs(agent) {
                (state.agent, state.idle) = (None, false);
                state.wake();
            }
            let ending = std::mem::take(&mut state.ending);
            let serve_stored = std::mem::take(&mut state.serve_stored);
            let waits = self.beside.outlives(&agent.id, ending);
            let again = std::mem::take(&mut state.again) || waits;
            (
                again,
                ending || serve_stored,
                state.closing,
                state.keeps_log,
            )
        };
        crashpoint::at(points::CHAT_AGENT_ENDED).await;
        pausepoint::at(points::CHAT_AGENT_ENDED).await;
        if closing {
            self.let_go(ctx, keeps_log).await;
        } else if again {
            self.serve_question(ctx).await;
        } else {
            self.come_to_rest(ctx, serves).await;
        }
        pausepoint::at(points::CHAT_AGENT_END_HANDLED).await;
    }

    async fn come_to_rest(self: &Arc<Self>, ctx: &CancelCtx, serves: bool) {
        if self.log.going_back().await.is_ok_and(|to| to.is_some()) {
            let _ = self.serve(ctx).await;
            return;
        }
        let Ok(head) = self.log.head().await else {
            return;
        };
        if self.leaves_for(&head).is_some() {
            let _ = self.claim(ctx).await;
            return;
        }
        if head.taken_from(self.h.id()) {
            return;
        }
        if serves
            && self
                .log
                .stored()
                .await
                .is_ok_and(|stored| !stored.is_empty())
        {
            let _ = self.serve(ctx).await;
            return;
        }
        if self.was_working().await {
            self.report(&head, false, true, false).await;
        }
        self.sync_compact_timer(ctx).await;
        if let Err(err) = self.log.rest().await {
            self.logf(&format!("close its session: {err}"));
        }
    }

    async fn stop_agent(self: &Arc<Self>, agent: &Agent) {
        let mut state = self.state.lock().await;
        self.stop_running(&mut state, agent.clone());
    }

    async fn restart_agent(self: &Arc<Self>, agent: &Agent, again: bool) {
        let mut state = self.state.lock().await;
        self.restart_running(&mut state, agent.clone(), again);
    }

    fn restart_running(self: &Arc<Self>, state: &mut State, agent: Agent, again: bool) {
        state.again |= again;
        self.stop_running(state, agent);
    }

    fn stop_running(self: &Arc<Self>, state: &mut State, agent: Agent) {
        state.ending = true;
        state.wake();
        self.asked.notify_waiters();
        let chat = self.clone();
        self.host().life().go("chatStop", async move {
            let ctx = chat.host().life().ctx();
            if let Err(err) = chat.end_agent(ctx, &agent).await {
                chat.logf(&format!("stop agent {}: {err}", agent.id));
            }
        });
    }

    async fn end_agent(&self, ctx: &CancelCtx, agent: &Agent) -> Result<(), harnesshost::Error> {
        match self.h.def().close {
            Some(how) => agent.host.finish(ctx, &agent.id, how).await,
            None => agent.host.stop(ctx, &agent.id).await,
        }
    }

    async fn leaving(&self, agent: &Agent) -> bool {
        let state = self.state.lock().await;
        state.ending || !state.runs(agent)
    }

    async fn rest(self: &Arc<Self>, agent: &Agent, idle: bool) {
        let mut state = self.state.lock().await;
        let runs = state.runs(agent);
        if runs {
            state.idle = idle;
        }
        let rests = idle && self.h.def().marks_background && runs;
        if !rests || state.ending || state.closing {
            state.wake();
            return;
        }
        if state.resting.is_some() {
            return;
        }
        state.rest_gen += 1;
        let (armed, chat, agent) = (state.rest_gen, self.clone(), agent.clone());
        let stop = move || -> BoxFuture<()> {
            Box::pin(async move {
                let mut state = chat.state.lock().await;
                let resting = state.resting.take_if(|(resting, _)| *resting == armed);
                if resting.is_some() {
                    chat.stop_running(&mut state, agent);
                }
            })
        };
        let host = self.host();
        let life = host.life();
        let timer = life.after_func(host.clock(), CHAT_IDLE_TIMER, IDLE_AFTER, stop);
        state.resting = Some((armed, timer));
    }

    /// Takes up the agent that ran when the last daemon stopped. False when there is none.
    async fn recover(self: &Arc<Self>, _ctx: &CancelCtx) -> Result<bool, Error> {
        let head = self.log.head().await?;
        let journal = &head.journal.host;
        if !head.journal_ended.is_empty() && head.journal_ended == *journal {
            self.remove_journal(journal).await;
            return Ok(false);
        }
        let Some((incarnation, id)) = journal_of(journal) else {
            return Ok(false);
        };
        let hosts = (self.h.deps().hosts)().await?;
        let host = hosts.find(incarnation).await?;
        if !exists(&host.agent_dir(id)).await? {
            return Ok(false);
        }
        let id = id.to_string();
        let mut state = self.state.lock().await;
        if state.agent.is_none() {
            let agent = Agent {
                host,
                id,
                credentials: None,
            };
            state.agent = Some(agent.clone());
            self.host().life().go("chat", self.clone().run(agent));
        }
        Ok(true)
    }

    async fn has_agent(&self) -> bool {
        self.state.lock().await.agent.is_some()
    }

    /// Starts an agent for the run that the last one left open, when no agent works on it. When none can start, such as on
    /// an outpost whose home is not connected yet, the run stays open for the next message.
    async fn go_on(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        if self.has_agent().await {
            return Ok(());
        }
        let head = self.log.head().await?;
        let ended = !head.journal_ended.is_empty() && head.journal_ended == head.journal.host;
        if !ended || !self.mapper().working(ctx).await? {
            return Ok(());
        }
        self.start(ctx).await
    }

    async fn report_rested(&self) -> Result<(), Error> {
        if self.has_agent().await {
            return Ok(());
        }
        let session = self.host().sessions().get(&self.id).await;
        if session.is_none_or(|session| session.state != "launching") {
            return Ok(());
        }
        let head = self.log.head().await?;
        if !head.journal.host.is_empty() {
            self.report(&head, false, false, false).await;
        }
        Ok(())
    }

    async fn close(self: &Arc<Self>, keeps_log: bool) {
        let agent = {
            let mut state = self.state.lock().await;
            state.keeps_log = keeps_log && (state.keeps_log || !state.closing);
            state.closing = true;
            state.stop_compact_timer();
            state.agent.clone()
        };
        match agent {
            Some(agent) => self.stop_agent(&agent).await,
            None => self.let_go(self.host().life().ctx(), keeps_log).await,
        }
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
            self.remove_journal(&head.journal.host).await;
        }
        match keeps_log {
            true => {
                if let Err(err) = self.log.rest().await {
                    self.logf(&format!("close its session: {err}"));
                }
            }
            false => self.remove(ctx).await,
        }
        self.h.forget(self).await;
        self.gone.send_replace(true);
    }

    async fn remove(&self, ctx: &CancelCtx) {
        self.forget_files(ctx).await;
        if let Err(err) = remove_folder(&self.folder()).await {
            self.logf(&format!("remove its files: {err}"));
        }
        if let Err(err) = self.store.remove(&self.id).await {
            self.logf(&format!("remove its log: {err}"));
        }
    }

    /// Where a mapper keeps files of the chat that are not in its log. It goes with the log.
    pub fn folder(&self) -> String {
        join(&[self.host().data_dir(), "chats", &self.id])
    }

    async fn remove_journal(&self, mark: &str) {
        let Some((incarnation, id)) = journal_of(mark) else {
            return;
        };
        let Ok(hosts) = (self.h.deps().hosts)().await else {
            return;
        };
        if let Ok(host) = hosts.find(incarnation).await {
            let _ = remove_folder(&host.agent_dir(id)).await;
        }
    }

    async fn was_working(&self) -> bool {
        let reported = self.reported.lock().await;
        reported.working || reported.waiting
    }

    async fn report(&self, head: &Head, working: bool, turned: bool, waiting: bool) {
        let mut reported = self.reported.lock().await;
        let position = head.position;
        if position <= 0 {
            return;
        }
        let background = !working && !waiting && !head.background.is_empty();
        let host = self.host();
        let first = reported.position == 0;
        let shown = match first {
            true => self.shown_state().await,
            false => String::new(),
        };
        if first && !working && !turned && !waiting && rests(&shown) {
            (reported.position, reported.background) = (position, background);
            return;
        }
        let same = working == reported.working
            && waiting == reported.waiting
            && background == reported.background;
        if !first && same && (position == reported.position || !turned) {
            return;
        }
        let background_ended = reported.background && !background && !turned;
        let restates = first
            && match (waiting, working) {
                (true, _) => shown == "pending_approval",
                (_, true) => shown == "working",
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
            ..*reported
        };
        let mut event = TurnEvent {
            turn: api::Turn::Ended,
            epoch: self.epoch().into(),
            seq: turn,
            ..TurnEvent::default()
        };
        if waiting {
            event.turn = api::Turn::Approval;
        } else if working {
            event.turn = api::Turn::Running;
        } else if background_ended {
            event.stop = Some(Stop {
                left: Some(Left::default()),
                ..Stop::default()
            });
        } else if turned || background {
            self.tell_run_end(&mut event, &mut reported, head, turned)
                .await;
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

    /// Reports the agent that started with nothing to do after one that did not start.
    async fn report_started(&self, head: &Head) {
        let mut reported = self.reported.lock().await;
        if reported.working || head.position <= reported.position {
            return;
        }
        reported.turn = next_turn(self.last_turn(&reported).await, head.position);
        reported.position = head.position;
        let event = TurnEvent {
            turn: api::Turn::Ended,
            epoch: self.epoch().into(),
            seq: reported.turn,
            silent: true,
            ..TurnEvent::default()
        };
        let host = self.host();
        let from = Reporter::Session(self.id.clone());
        host.events().turn(&from, host.clock().wall(), event).await;
    }

    /// Reports a run as failed that the log cannot say so of.
    async fn report_paused(&self, why: &Error) {
        let mut reported = self.reported.lock().await;
        let told_of_work = reported.working || reported.waiting || reported.background;
        let first = reported.position == 0;
        if !told_of_work && (!first || rests(&self.shown_state().await)) {
            return;
        }
        let turn = next_turn(self.last_turn(&reported).await, reported.position);
        *reported = Reported {
            turn,
            working: false,
            waiting: false,
            background: false,
            ..*reported
        };
        self.h.report_failed(&self.id, turn, why).await;
    }

    async fn shown_state(&self) -> String {
        let session = self.host().sessions().get(&self.id).await;
        session.map(|session| session.state).unwrap_or_default()
    }

    async fn last_turn(&self, reported: &Reported) -> u64 {
        match reported.turn {
            0 => {
                let sessions = self.host().sessions();
                sessions.last_turn(&self.id, self.epoch()).await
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
        let session = self.host().sessions().get(&self.id).await;
        session.is_some_and(|session| session.bot.is_some())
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
        self.drain_rings().await;
        for ring in unwritten {
            self.settle_ring(ring).await;
        }
    }

    async fn drain_rings(self: &Arc<Self>) {
        match self.log.unsettled_rings().await {
            Err(err) => self.logf(&format!("read unsettled rings: {err}")),
            Ok(unsettled) => {
                for ring in unsettled {
                    self.settle_ring(ring).await;
                }
            }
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
        let (settle, mut settled) = oneshot::channel();
        let done = Box::new(move || {
            let _ = settle.send(());
        });
        let events = self.host().events();
        events.settled(&id, ring, false, None, done).await;
        match settled.try_recv() {
            Ok(()) => self.ring_settled(&id).await,
            Err(oneshot::error::TryRecvError::Closed) => {}
            Err(oneshot::error::TryRecvError::Empty) => {
                let chat = self.clone();
                self.host().life().go("chatRing", async move {
                    let ctx = chat.host().life().ctx();
                    if let Ok(Ok(())) = ctx.wait(settled).await {
                        chat.ring_settled(&id).await;
                    }
                });
            }
        }
    }

    async fn ring_settled(&self, id: &str) {
        if self.host().life().ctx().err().is_none() {
            let batch = Batch {
                inputs: vec![InputChange::SettleRing(id.into())],
                ..Batch::default()
            };
            if let Err(err) = self.log.commit(batch).await {
                self.logf(&format!("mark ring {id} settled: {err}"));
            }
        }
        self.draining.lock().remove(id);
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
        let stop = format!("stop/{request}");
        loop {
            if self.log.entry(&stop).await?.is_some() {
                return Ok(());
            }
            let turned_at = self.log.head().await?.turned_at;
            let conversation = timeline::conversation(&self.id, turned_at);
            if target.is_some_and(|target| target.conversation != conversation) {
                return Err(StopTargetOver.into());
            }
            let inputs = self.log.stored().await?;
            let running = self.run_working(ctx).await?;
            if target.is_none() {
                if !running && inputs.is_empty() {
                    return Ok(());
                }
                self.state.lock().await.stop_asked += 1;
            }
            let now = self.now();
            let (compacts, words): (Vec<&Input>, Vec<&Input>) =
                inputs.iter().partition(|input| !input.compact.is_empty());
            let withdrawn = words.into_iter().map(|input| Withdrawn {
                input: input.id.clone(),
                author: input.author.clone(),
                text: match input.shown.is_empty() {
                    true => input.text.clone(),
                    false => input.shown.clone(),
                },
                pictures: input.pictures.clone(),
            });
            let notice = Notice {
                event: NoticeEvent::INTERRUPTED,
                author: Some(self.h.person().await),
                request_id: request.into(),
                at: now,
                withdrawn: withdrawn.collect(),
                ..Notice::default()
            };
            let withdraw = inputs
                .iter()
                .map(|input| moved(input, InputState::WITHDRAWN));
            let batch = Batch {
                inputs: withdraw.collect(),
                entries: vec![Change::Add(Add {
                    id: stop.clone(),
                    data: Data::Notice(notice),
                })],
                cancel_holds: true,
                stopped_at: Some(now),
                running: target.map(|target| target.entry),
                ..Batch::default()
            };
            match self.commit(self.host().life().ctx(), batch).await {
                Err(err) if cause::<NotRunning>(&*err).is_some() => {
                    return Err(StopTargetOver.into());
                }
                Err(err) if cause::<Conflict>(&*err).is_some() => continue,
                Err(err) => return Err(err),
                Ok(_) => {}
            }
            self.asked.notify_waiters();
            self.drain_rings().await;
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
        self.host().events().compaction(&self.id, failed).await;
    }

    /// Returns once the log has all that the chat's agent wrote before the call. An agent's output and its calls of attn's
    /// tools come by two ways, so what it calls about can be on its way still.
    async fn hear(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let Some(agent) = self.state.lock().await.agent.clone() else {
            return Ok(());
        };
        agent.host.read_output(ctx, &agent.id).await?;
        let path = harnesshost::journal_path(&agent.dir());
        let written = match files::run(move |fs| fs.metadata(&path)).await {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            journal => journal?.len() as i64,
        };
        pausepoint::at(points::CHAT_HEARING).await;
        let journal = agent.journal();
        loop {
            let head = self.log.head().await?;
            let has_all = head.journal.host == journal && head.journal.offset >= written;
            let ended = head.journal_ended == journal;
            if has_all || ended || !self.state.lock().await.runs(&agent) {
                return Ok(());
            }
            self.log.wait(ctx, head.position).await?;
        }
    }

    async fn place(&self, ctx: &CancelCtx, card: api::Card) -> Result<String, Error> {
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
    async fn send(&self, ctx: &CancelCtx, text: String) -> Result<bool, Error> {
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

    /// Commits the batch unless who asked for it has stopped waiting, or the daemon stops. What the batch says can come
    /// from work that was given up with it.
    async fn commit(&self, ctx: &CancelCtx, batch: Batch) -> Result<Head, Error> {
        if let Some(ended) = ctx.err() {
            return Err(ended.into());
        }
        let mut done = Vec::new();
        for change in &batch.inputs {
            if let InputChange::Move(moved) = change
                && self.sends_anyway(&moved.id)
            {
                done.push(moved.id.clone());
            }
        }
        let head = self.log.commit(batch).await?;
        if !done.is_empty() {
            self.forget_allowed(&done);
        }
        Ok(head)
    }

    /// Starts an agent for what the chat holds, or shows in the chat why none could start. What the chat holds waits for
    /// the next start when this one was given up.
    async fn serve(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        let started = self.start(ctx).await;
        if let Err(reason) = &started {
            self.logf(&format!("start its agent: {reason}"));
            if ctx.err().is_some() {
                return started;
            }
            let failure = Failure::from_error(reason, FailureKind::NotStarted);
            let shown = self.show_not_started(failure).await;
            if let Err(err) = shown {
                self.logf(&format!("show that its agent could not start: {err}"));
            }
        }
        started
    }

    async fn show_not_started(self: &Arc<Self>, failure: Failure) -> Result<(), Error> {
        let stored = self.log.stored().await?;
        let open = run_open(&self.log).await?;
        let compaction = open_compaction(&self.log).await?;
        if !open && compaction.is_none() && stored.is_empty() {
            return Ok(());
        }
        let head = self.log.head().await?;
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
            self.drain_rings().await;
        }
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
    ) -> Result<(), Error> {
        if let Err(reason) = self.start(ctx).await {
            let shown = self.show_start_failed(ctx, failed, &reason).await;
            return match shown {
                Ok(()) => Err(reason),
                Err(err) => Err(format!("{reason}\n{err}").into()),
            };
        }
        let batch = Batch {
            entries: vec![notice],
            stopped_at: Some(0),
            ..Batch::default()
        };
        let head = self.continued(ctx, batch).await?;
        self.report_started(&head).await;
        Ok(())
    }

    async fn continued(&self, ctx: &CancelCtx, batch: Batch) -> Result<Head, Error> {
        self.beside.drop_question(GOT_MESSAGE);
        self.commit(ctx, batch).await.map_err(|err| {
            if cause::<Conflict>(&*err).is_some() {
                return "the chat's last run was continued already".into();
            }
            err
        })
    }

    async fn resume(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        if self.mapper().working(ctx).await? {
            return Err("the chat is working".into());
        }
        let run = last_run(&self.log, true).await?;
        let Some(ended) = run
            .end
            .as_ref()
            .filter(|ended| !ended.end.outcome.completed())
        else {
            return Err("the chat's last run did not end short of an answer".into());
        };
        let head = self.log.head().await?;
        self.h
            .check_model(ctx, &head.desired, false, api::Voice::User)
            .await?;
        let speech = self.log.speech_before(ended.seq).await?;
        let id = format!("continue/{}", ended.id);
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
            return self.start_again(ctx, &ended.id, notice).await;
        }
        let inputs = match was_unsent {
            true => run.resend(&id),
            false => vec![Input {
                id,
                author: attn_author(),
                turn: TurnUse::Queue,
                text: run.facts(&ended.end),
                from: Some(from_attn()),
                ..Input::default()
            }],
        };
        let taken = inputs
            .into_iter()
            .map(|input| InputChange::Take(Box::new(input)));
        let batch = Batch {
            inputs: taken.collect(),
            entries: vec![notice],
            stopped_at: Some(0),
            ..Batch::default()
        };
        self.continued(ctx, batch).await?;
        self.clear_start_refusal();
        self.serve(ctx).await
    }

    async fn approve(
        &self,
        ctx: &CancelCtx,
        call: &str,
        approval: api::Approval,
    ) -> Result<(), Error> {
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
                return self.answered(call, &answer.choice).await;
            }
            if answer.rule.is_none() && keeps {
                let scope = approval.choice.to_string();
                let rule = self
                    .keep_rule(ctx, call, &scope, &approval.patterns)
                    .await?;
                answer.rule = Some(rule);
            }
            let batch = Batch {
                answers: vec![answer.clone()],
                ..Batch::default()
            };
            match self.log.commit(batch).await {
                Err(err) if cause::<Conflict>(&*err).is_some() => {}
                Err(err) => return Err(err),
                Ok(_) => {
                    self.asked.notify_waiters();
                    return Ok(());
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
            .keep(ctx, &self.id, scope, &approval.tool, patterns)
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
