//! What a chat does for its agent, as tasks of the chat's session. The kernel runs a task on the thread that has the sessions, and
//! the work of a step runs on the daemon's own threads.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use attn_rt::{clock, panics, pausepoint};
use attnx_kernel::{
    ROOT_CONVERSATION, Run, Runner, Session, SessionError, Step, Task, TaskError, TaskId,
    TaskOutcome, TaskOwner, TaskQuery, TaskRecord, TaskStatus, Tasks, Tx,
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use super::kernel::{Checkpoints, TASK_ASKED};
use super::session::{Commits, Kept};
use super::{Batch, Committed, FailureKind, Head, Mark, Result};
use crate::Error;
use crate::error::errors;

errors! {
    Interrupted = "chatlog: the step of the chat was cut off";
}

/// What the tasks of a chat do outside of its log.
pub trait AgentWork: Send + Sync {
    /// Reads on in the agent's journal, one batch in each turn, until a turn commits nothing. The task then waits for the next
    /// time it is asked to, while the run goes on. An error, or a panic, ends the open run as failed and takes no more of that
    /// journal.
    fn drain(self: Arc<Self>, turn: TaskStep) -> BoxFuture<'static, Result<(), Error>>;

    /// Starts the agent with that id, or finds it running, and commits its journal.
    fn start(
        self: Arc<Self>,
        agent: String,
        turn: TaskStep,
    ) -> BoxFuture<'static, Result<(), Error>>;

    /// Has the host end the agent with that journal.
    fn stop(self: Arc<Self>, journal: String) -> BoxFuture<'static, Result<(), Error>>;

    /// Has the harness take the chat over that it was set aside for. An error, or a panic, ends the switch as failed.
    fn switch(self: Arc<Self>, to: String, turn: TaskStep)
    -> BoxFuture<'static, Result<(), Error>>;

    /// Takes the chat to the place that the input goes on from, or returns what a go-back that was given up left, one step in
    /// each turn. An error, or a panic, leaves the chat where it is.
    fn go_back(
        self: Arc<Self>,
        input: String,
        turn: TaskStep,
    ) -> BoxFuture<'static, Result<(), Error>>;
}

/// One step of a task. The next one begins once this one's work has ended.
pub struct TaskStep {
    /// Where a drain reads on.
    pub from: Mark,
    /// A daemon before this one began the step, and may have done all of it.
    pub again: bool,
    commits: mpsc::UnboundedSender<Commit>,
}

/// What a task does after a commit.
pub enum Next {
    /// Its next turn has this in `from`.
    GoOn(i64),
    Done,
    /// The task ends as failed, with why. The batch says so in the chat.
    Failed(String),
}

enum Changes {
    Batch(Box<Batch>),
    Turn { input: String, harness: String },
    Silent { journal: String, at: i64 },
}

struct Commit {
    changes: Changes,
    next: Next,
    answer: oneshot::Sender<Result<Committed>>,
}

impl TaskStep {
    /// Commits the batch together with what the task does next.
    pub async fn commit(&self, batch: Batch, next: Next) -> Result<Head> {
        Ok(self.commit_step(batch, next).await?.head)
    }

    /// Commits the batch and returns the new head, any dropped compactions, and whether words returned.
    pub async fn commit_step(&self, batch: Batch, next: Next) -> Result<Committed> {
        self.store(Changes::Batch(Box::new(batch)), next).await
    }

    /// Makes the place that the input goes on from the live one, with what the input has ready. The task is done then.
    pub async fn turn(&self, input: &str, harness: &str) -> Result<Head> {
        let (input, harness) = (input.into(), harness.into());
        Ok(self
            .store(Changes::Turn { input, harness }, Next::Done)
            .await?
            .head)
    }

    /// Ends the open run of the drain's agent, which did not do in time what it had to, and takes no more of its journal.
    pub async fn give_up_silent(&self, why: String, at: i64) -> Result<Head> {
        let journal = self.from.host.clone();
        let silent = Changes::Silent { journal, at };
        Ok(self.store(silent, Next::Failed(why)).await?.head)
    }

    async fn store(&self, changes: Changes, next: Next) -> Result<Committed> {
        let (answer, answered) = oneshot::channel();
        let commit = Commit {
            changes,
            next,
            answer,
        };
        let _ = self.commits.send(commit);
        answered.await.map_err(|_| Interrupted)?
    }
}

/// What a task was asked to do. The kernel keeps it for good, so it holds no words of the chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Asked {
    Drain { journal: String, offset: i64 },
    Start { agent: String },
    Stop { journal: String },
    GoBack { input: String },
    Switch { from: String, to: String },
}

impl Asked {
    fn journal(&self) -> &str {
        match self {
            Asked::Drain { journal, .. } | Asked::Stop { journal } => journal,
            Asked::Start { .. } | Asked::GoBack { .. } | Asked::Switch { .. } => "",
        }
    }

    /// Whether the kernel settles it in the log when it cannot go on.
    fn settles(&self) -> bool {
        matches!(
            self,
            Asked::Drain { .. } | Asked::GoBack { .. } | Asked::Switch { .. }
        )
    }

    /// Whether the chat goes on meanwhile. Who starts an agent waits for the end of the one before it, so for its stop.
    fn goes_on_beside(&self) -> bool {
        matches!(self, Asked::Switch { .. } | Asked::Stop { .. })
    }

    /// Whether one task can do both.
    fn is_met_by(&self, other: &Asked) -> bool {
        match (self, other) {
            (Asked::Drain { .. }, Asked::Drain { .. }) => true,
            (asked, other) => asked == other,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Reached {
    offset: i64,
    steps: u64,
}

/// Who does the tasks' work now. A task can outlast the chat that asked for it.
pub(super) struct Hands {
    pub work: Arc<dyn AgentWork>,
    pub tell: Tell,
}

/// How often a drain was asked to read on, and how many of those times it has read all there was.
struct Drain {
    asked: watch::Sender<u64>,
    read: watch::Sender<u64>,
    /// It runs in this process, so that it takes up what is asked by itself.
    runs: Cell<bool>,
    /// It stored something in this process. The kernel ends a task that five daemons in a row died in without a commit, so
    /// one that only waits must not outlive its daemon.
    has_stored: Cell<bool>,
}

impl Default for Drain {
    fn default() -> Drain {
        Drain {
            asked: watch::Sender::new(0),
            read: watch::Sender::new(0),
            runs: Cell::default(),
            has_stored: Cell::default(),
        }
    }
}

impl Drain {
    fn ask(&self) {
        self.asked.send_modify(|asked| *asked += 1);
    }

    fn rests(&self) -> bool {
        *self.read.borrow() >= *self.asked.borrow()
    }

    /// Returns when the drain is asked for more than that.
    async fn is_asked_past(&self, read: u64) {
        let mut asked = self.asked.subscribe();
        let _ = asked.wait_for(|asked| *asked > read).await;
    }

    async fn has_read(&self, asked: u64) {
        let _ = self.read.subscribe().wait_for(|read| *read >= asked).await;
    }

    fn ended(&self) {
        self.runs.set(false);
        self.has_stored.set(false);
    }
}

/// A chat's log, for the work on it that comes from outside and for the tasks of its session.
pub(super) struct Shelf {
    pub kept: Arc<Mutex<Kept>>,
    /// The log while the kernel can settle a task. A settlement runs inside a commit, where it cannot wait for the log: who
    /// has the log can wait for that commit.
    lent: RefCell<Option<OwnedMutexGuard<Kept>>>,
    /// The tasks that the kernel can settle before anything of them runs again. The log stays lent for all of them.
    lent_for: RefCell<HashSet<TaskId>>,
    /// The tasks that have not ended, once they were read.
    live: RefCell<Option<Vec<(TaskId, Asked)>>>,
    /// Who asked for each of them in this process. Whatever drives the session runs the tasks of all.
    asked_by: RefCell<Vec<(Asked, Arc<dyn AgentWork>)>>,
    failed: RefCell<HashMap<TaskId, Error>>,
    over: RefCell<Option<String>>,
    /// The tasks that the last session left and no drive of this one has taken up. The kernel can settle them before any step runs.
    left_to_settle: RefCell<Vec<TaskId>>,
    hands: RefCell<Option<Rc<Hands>>>,
    /// How many wait for work of the hands.
    waiting: Cell<usize>,
    drain: Drain,
}

impl Shelf {
    pub(super) fn new(kept: Kept) -> Shelf {
        #[expect(
            clippy::arc_with_non_send_sync,
            reason = "a guard that owns its lock needs an Arc, and this one stays on its thread"
        )]
        let kept = Arc::new(Mutex::new(kept));
        Shelf {
            kept,
            lent: RefCell::default(),
            lent_for: RefCell::default(),
            live: RefCell::default(),
            asked_by: RefCell::default(),
            failed: RefCell::default(),
            over: RefCell::default(),
            left_to_settle: RefCell::default(),
            hands: RefCell::default(),
            waiting: Cell::default(),
            drain: Drain::default(),
        }
    }

    async fn lend(&self, tasks: impl IntoIterator<Item = TaskId>) {
        if self.lent.borrow().is_none() {
            let kept = self.kept.clone().lock_owned().await;
            self.lent.replace(Some(kept));
        }
        self.lent_for.borrow_mut().extend(tasks);
    }

    fn take_back(&self, task: TaskId) {
        self.lent_for.borrow_mut().remove(&task);
        self.give_back(self.lent.take());
    }

    fn give_back(&self, kept: Option<OwnedMutexGuard<Kept>>) {
        if !self.lent_for.borrow().is_empty() {
            self.lent.replace(kept);
        }
    }

    fn take_all_back(&self) {
        self.lent_for.take();
        self.lent.take();
    }

    /// Whether a task goes on that the session must stay open for. A drain that rests goes on in the next session.
    pub(super) fn is_busy(&self) -> bool {
        let live = self.live.borrow();
        let mut live = live.iter().flatten();
        live.any(|(_, asked)| !matches!(asked, Asked::Drain { .. }) || !self.drain.rests())
    }

    pub(super) fn is_draining(&self) -> bool {
        self.has_live_drain() && !self.drain.rests()
    }

    pub(super) fn is_handed_to(self: &Rc<Self>, hands: Hands) -> Handed {
        self.hands.replace(Some(Rc::new(hands)));
        self.waiting.update(|waiting| waiting + 1);
        Handed(self.clone())
    }

    fn hands(&self) -> Rc<Hands> {
        let hands = self.hands.borrow().clone();
        hands.expect("who asked for the work waits for it")
    }

    fn has_live_drain(&self) -> bool {
        let live = self.live.borrow();
        let mut live = live.iter().flatten();
        live.any(|(_, asked)| matches!(asked, Asked::Drain { .. }))
    }

    /// Why the session ended while a task went on in it.
    pub(super) fn over(&self) -> Option<String> {
        self.over.borrow().clone()
    }

    fn live_settling(&self) -> Vec<TaskId> {
        let live = self.live.borrow();
        let settling = live.iter().flatten().filter(|(_, asked)| asked.settles());
        settling.map(|(id, _)| *id).collect()
    }

    /// Finds the tasks that the last session left.
    async fn find_live(&self, session: &Session) -> Result<()> {
        if self.live.borrow().is_some() {
            return Ok(());
        }
        let mut live = Vec::new();
        for status in [TaskStatus::Pending, TaskStatus::Running] {
            let query = TaskQuery {
                kind: Some(AgentTask::KIND.into()),
                status: Some(status),
                ..TaskQuery::default()
            };
            let found = session.read(|records| records.scan_tasks(query, MOST_LIVE, None));
            for task in found.await?.items {
                live.push((task.id, serde_json::from_value(task.input)?));
            }
        }
        self.live.replace(Some(live));
        self.left_to_settle.replace(self.live_settling());
        Ok(())
    }

    /// Whether a task goes on that no drive takes up by itself.
    fn needs_drive(&self) -> bool {
        let live = self.live.borrow();
        let mut live = live.iter().flatten();
        live.any(|(_, asked)| match asked {
            Asked::Drain { .. } => !self.drain.rests() && !self.drain.runs.get(),
            _ => true,
        })
    }

    fn live_for(&self, asked: &Asked) -> Option<(TaskId, Asked)> {
        let live = self.live.borrow();
        let mut live = live.iter().flatten();
        live.find(|(_, other)| asked.is_met_by(other)).cloned()
    }

    /// The tasks that go on beside the chat's agent, or the ones that end before another starts. A drain is for the one that
    /// follows the agent to wait for.
    fn live_tasks(&self, beside: bool) -> Vec<TaskId> {
        let live = self.live.borrow();
        let effects = live
            .iter()
            .flatten()
            .filter(|(_, asked)| !matches!(asked, Asked::Drain { .. }));
        let tasks = effects.filter(|(_, asked)| asked.goes_on_beside() == beside);
        tasks.map(|(id, _)| *id).collect()
    }

    fn live_drains(&self) -> Vec<TaskId> {
        let live = self.live.borrow();
        let drains = live
            .iter()
            .flatten()
            .filter(|(_, asked)| matches!(asked, Asked::Drain { .. }));
        drains.map(|(id, _)| *id).collect()
    }

    fn work_of(&self, asked: &Asked) -> Arc<dyn AgentWork> {
        let asked_by = self.asked_by.borrow();
        let mut asked_by = asked_by.iter();
        let own = asked_by.find(|(other, _)| other == asked);
        own.map_or_else(|| self.hands().work.clone(), |(_, work)| work.clone())
    }

    /// Has who asked last do the task.
    fn is_asked_by_hands(&self, task: &Asked) {
        let work = self.hands().work.clone();
        let mut asked_by = self.asked_by.borrow_mut();
        asked_by.retain(|(other, _)| other != task);
        asked_by.push((task.clone(), work));
    }

    fn has_ended(&self, id: TaskId) {
        if let Some(live) = &mut *self.live.borrow_mut()
            && let Some(at) = live.iter().position(|(other, _)| *other == id)
        {
            let (_, ended) = live.remove(at);
            self.asked_by
                .borrow_mut()
                .retain(|(asked, _)| *asked != ended);
        }
        if !self.has_live_drain() {
            self.drain.ended();
        }
    }
}

/// Kept by who waits for work. Once nobody does, the hands go, so that a session that stays open keeps no chat alive.
pub(super) struct Handed(Rc<Shelf>);

impl Drop for Handed {
    fn drop(&mut self) {
        let Handed(shelf) = self;
        shelf.waiting.update(|waiting| waiting - 1);
        if shelf.waiting.get() == 0 {
            shelf.hands.take();
            shelf.asked_by.take();
        }
    }
}

// A chat has at most one drain, one start and one stop for each agent, and an agent starts once the one before it has ended.
const MOST_LIVE: usize = 16;

/// Work on the daemon's threads that ends with the step that waits for it.
struct Beside<T>(JoinHandle<T>);

impl<T> Drop for Beside<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Stores a change in the commit that takes a task to its next step.
struct Stepping<'a>(&'a Run<AgentTask>, Step<AgentTask>);

impl Commits for Stepping<'_> {
    async fn store<T>(
        self,
        change: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let mut made = None;
        let steps = self.0.commit(async |tx| {
            made = Some(change(tx).await?);
            Ok::<_, SessionError>(self.1)
        });
        steps.await?;
        Ok(made.expect("a commit that is stored has run its change"))
    }
}

/// Stores a change in the commit that settles a task.
struct Settling<'a, 't>(&'a mut Tx<'t>);

impl Commits for Settling<'_, '_> {
    const IN_A_COMMIT: bool = true;

    async fn store<T>(
        self,
        change: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        change(self.0).await
    }
}

/// Tells those who wait for the log how far it has come.
pub(super) type Tell = Rc<dyn Fn(i64)>;

/// What drives the tasks of a chat.
#[derive(Clone)]
pub(super) struct Drives {
    pub session: Session,
    pub shelf: Rc<Shelf>,
    pub checkpoints: Rc<Checkpoints>,
    pub runtime: Handle,
}

/// The tasks that do what was asked.
pub(super) struct Begun {
    tasks: Vec<TaskId>,
    /// Which time that the drain was asked this was.
    reads: u64,
    pub needs_drive: bool,
}

struct AgentTask(Drives);

impl AgentTask {
    /// Returns whether the commit succeeded and whether it advanced the chat.
    async fn commit(&self, run: &Run<Self>, at: Reached, commit: Commit) -> (bool, bool) {
        let Commit {
            changes,
            next,
            answer,
        } = commit;
        let why = match &next {
            Next::Failed(why) => why.clone(),
            Next::GoOn(_) | Next::Done => String::new(),
        };
        let step = match next {
            Next::GoOn(offset) => Step::Go(Reached {
                offset,
                steps: at.steps + 1,
            }),
            Next::Done => Step::Done(()),
            Next::Failed(why) => Step::Failed {
                error: TaskError::new(why),
                result: None,
            },
        };
        let mut kept = self.0.shelf.kept.lock().await;
        let stored = kept.change_in(Stepping(run, step), async |kept| match changes {
            Changes::Batch(batch) => kept.commit_batch(*batch).await,
            Changes::Turn { input, harness } => {
                let turned = kept.turn(&input, &harness).await?;
                Ok((
                    Committed {
                        head: kept.head(),
                        dropped_compactions: Vec::new(),
                        returned_words: false,
                    },
                    turned,
                ))
            }
            Changes::Silent { journal, at } => {
                let kind = FailureKind::AgentSilent;
                let (head, changed) = kept.give_up(&journal, kind, &why, at).await?;
                Ok((
                    Committed {
                        head,
                        dropped_compactions: Vec::new(),
                        returned_words: false,
                    },
                    changed,
                ))
            }
        });
        let stored = stored.await;
        drop(kept);
        let ok = stored.is_ok();
        let position = stored.as_ref().ok().and_then(|(_, position)| *position);
        if let Some(position) = position {
            (self.0.shelf.hands().tell)(position);
        }
        let _ = answer.send(stored.map(|(committed, _)| committed));
        (ok, position.is_some())
    }

    /// Takes steps until one is stored. A drain reads only when it is asked to, also the one that the last daemon left: whoever
    /// follows the agent asks. One that has read all waits for more while it may stay. The kernel counts each daemon that dies
    /// with it, also while it waits, so one that the last daemon left is counted from the start.
    async fn drain(&self, run: &Run<Self>, at: Reached) -> Result<()> {
        let Drives {
            shelf, checkpoints, ..
        } = &self.0;
        shelf.drain.runs.set(true);
        let read = *shelf.drain.read.borrow();
        shelf.drain.is_asked_past(read).await;
        let may_have_rested = at.steps > 0 && !shelf.drain.has_stored.get();
        if may_have_rested {
            let anew = Step::Go(Reached { steps: 0, ..at });
            return Ok(run.commit(async |_| Ok::<_, SessionError>(anew)).await?);
        }
        loop {
            let asked = *shelf.drain.asked.borrow();
            if self.step(run, at).await? {
                shelf.drain.has_stored.set(true);
                checkpoints.wait_when_too_many().await;
                return Ok(());
            }
            let stays = shelf.drain.has_stored.get()
                && shelf.kept.lock().await.run_goes_on(run.input().journal());
            if !stays {
                return Ok(run
                    .commit(async |_| Ok::<_, SessionError>(Step::Done(())))
                    .await?);
            }
            shelf.drain.read.send_replace(asked);
            checkpoints.run_when_due().await;
            shelf.drain.is_asked_past(asked).await;
        }
    }

    /// True when the step was stored.
    async fn step(&self, run: &Run<Self>, at: Reached) -> Result<bool> {
        let (send, mut commits) = mpsc::unbounded_channel();
        let again = run.record().restarts.is_some();
        let turn = move |journal: &str| TaskStep {
            from: Mark {
                host: journal.into(),
                offset: at.offset,
            },
            again,
            commits: send,
        };
        let work = self.0.shelf.work_of(run.input());
        let work = match run.input() {
            Asked::Drain { journal, .. } => work.drain(turn(journal)),
            Asked::Start { agent } => work.start(agent.clone(), turn("")),
            Asked::Stop { journal } => {
                drop(turn);
                work.stop(journal.clone())
            }
            Asked::GoBack { input } => work.go_back(input.clone(), turn("")),
            Asked::Switch { to, .. } => work.switch(to.clone(), turn("")),
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "it ends with the step that waits for it"
        )]
        let mut work = Beside(self.0.runtime.spawn(panics::catch_in(work)));
        let (mut has_stepped, mut reached) = (false, at.offset);
        while let Some(commit) = commits.recv().await {
            let next = match commit.next {
                Next::GoOn(offset) => Some(offset),
                Next::Done | Next::Failed(_) => None,
            };
            let (ok, stepped) = self.commit(run, at, commit).await;
            if ok && let Some(offset) = next {
                reached = offset;
            }
            has_stepped |= stepped;
        }
        match (&mut work.0).await {
            Ok(Ok(done)) => done?,
            Ok(Err(panicked)) => return Err(panicked.into()),
            Err(_) => return Err(Interrupted.into()),
        }
        if !has_stepped && reached > at.offset {
            let step = Step::Go(Reached {
                offset: reached,
                steps: at.steps + 1,
            });
            run.commit(async |_| Ok::<_, SessionError>(step)).await?;
            has_stepped = true;
        }
        Ok(has_stepped)
    }
}

impl Task for AgentTask {
    const KIND: &'static str = "chat.agent";
    const VERSION: u32 = 1;
    type Input = Asked;
    type Checkpoint = Reached;
    type Output = ();

    fn start(asked: &Asked) -> Reached {
        let offset = match asked {
            Asked::Drain { offset, .. } => *offset,
            Asked::Start { .. }
            | Asked::Stop { .. }
            | Asked::GoBack { .. }
            | Asked::Switch { .. } => 0,
        };
        Reached { offset, steps: 0 }
    }

    async fn run(&self, run: &Run<Self>, at: Reached) -> Result<(), TaskError> {
        let drains = matches!(run.input(), Asked::Drain { .. });
        let settles = run.input().settles();
        if settles {
            self.0.shelf.take_back(run.id());
        }
        let done = match drains {
            true => self.drain(run, at).await,
            false => match self.step(run, at).await {
                Ok(false) => {
                    let done = Step::Done(());
                    return Ok(run.commit(async |_| Ok::<_, SessionError>(done)).await?);
                }
                stepped => stepped.map(drop),
            },
        };
        let Err(err) = done else {
            return Ok(());
        };
        let error = TaskError::new(err.to_string());
        self.0.shelf.failed.borrow_mut().insert(run.id(), err);
        if settles {
            self.0.shelf.lend([run.id()]).await;
            return Err(error);
        }
        let failed = Step::Failed {
            error,
            result: None,
        };
        Ok(run.commit(async |_| Ok::<_, SessionError>(failed)).await?)
    }

    async fn abort(&self, run: &Run<Self>, _: Reached) -> Result<(), TaskError> {
        let aborted = Step::Aborted {
            reason: None,
            result: None,
        };
        Ok(run.commit(async |_| Ok::<_, SessionError>(aborted)).await?)
    }

    async fn faulted(
        &self,
        tx: &mut Tx<'_>,
        task: &TaskRecord,
        error: &TaskError,
    ) -> Result<(), SessionError> {
        let refused = |why: String| SessionError::Rejected(why);
        let asked = Asked::deserialize(&task.input).map_err(|err| refused(err.to_string()))?;
        if !asked.settles() {
            return Ok(());
        }
        let shelf = &self.0.shelf;
        shelf.lent_for.borrow_mut().remove(&task.id);
        let lent = shelf.lent.take();
        let mut kept = lent.ok_or_else(|| refused("the chat's log is in use".into()))?;
        let at = clock::process().now();
        let at = at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let settled = kept.change_in(Settling(tx), async |kept| {
            let (at, why) = (at.as_millis() as i64, &error.message);
            match &asked {
                Asked::Drain { journal, .. } => {
                    let kind = FailureKind::AttnFailed;
                    kept.give_up(journal, kind, why, at).await
                }
                Asked::GoBack { input } => kept.give_up_go_back(input, why, at).await,
                Asked::Switch { from, to } => kept.give_up_switch(from, to, why, at).await,
                Asked::Start { .. } | Asked::Stop { .. } => Ok((kept.head(), false)),
            }
        });
        let settled = settled.await;
        shelf.give_back(Some(kept));
        settled.map(drop).map_err(|err| refused(err.to_string()))
    }
}

impl Drives {
    /// Runs the tasks of the session until none can go on.
    pub(super) async fn drive(self) {
        let Drives { session, shelf, .. } = &self;
        let task = AgentTask(self.clone());
        let runner = Runner::new(session.clone(), Tasks::default().with(task));
        let driven = panics::catch_in(runner.drive()).await;
        shelf.take_all_back();
        let why = match driven {
            Ok(Ok(_)) => return self.checkpoints.run_when_due().await,
            Ok(Err(err)) => err.to_string(),
            Err(panicked) => {
                let _ = session.close().await;
                panicked
            }
        };
        shelf.over.replace(Some(why));
    }

    /// Has a task do what was asked, or one that does it already, and gives each to wait for.
    pub(super) async fn begin(&self, asked: Option<Asked>) -> Result<Begun> {
        let shelf = &self.shelf;
        shelf.find_live(&self.session).await?;
        if let Some(Asked::Drain { .. }) = asked {
            shelf.drain.ask();
        }
        let tasks = match asked {
            Some(asked) => vec![self.task_for(asked).await?],
            None => shelf.live_tasks(false),
        };
        let needs_drive = shelf.needs_drive();
        if needs_drive {
            let left = shelf.left_to_settle.take();
            if !left.is_empty() {
                shelf.lend(left).await;
            }
        }
        Ok(Begun {
            tasks,
            reads: *shelf.drain.asked.borrow(),
            needs_drive,
        })
    }

    async fn task_for(&self, asked: Asked) -> Result<TaskId> {
        let Drives { session, shelf, .. } = self;
        if let Some((id, live)) = shelf.live_for(&asked) {
            shelf.is_asked_by_hands(&live);
            return Ok(id);
        }
        shelf.is_asked_by_hands(&asked);
        pausepoint::at(TASK_ASKED).await;
        let owner = TaskOwner::Conversation(ROOT_CONVERSATION);
        let input = asked.clone();
        let created =
            session.commit(async |tx: &mut Tx<'_>| tx.create_task::<AgentTask>(owner, input).await);
        let id = created.await?;
        if let Some(live) = &mut *shelf.live.borrow_mut() {
            live.push((id, asked));
        }
        Ok(id)
    }

    /// Returns once the tasks have ended, or a drain among them has read what it was asked to.
    pub(super) async fn finishes(&self, begun: &Begun) -> Result<()> {
        let drains = self.shelf.live_drains();
        let mut finished = Ok(());
        for id in &begun.tasks {
            let ended = self.end_of(*id);
            let one = match drains.contains(id) {
                true => tokio::select! {
                    biased;
                    () = self.shelf.drain.has_read(begun.reads) => Ok(()),
                    ended = ended => ended,
                },
                false => ended.await,
            };
            finished = finished.and(one);
        }
        finished
    }

    /// Returns once no drain reads, also when nobody asked for the one that the last daemon left.
    pub(super) async fn drains_rest(&self, begun: &Begun) {
        for id in self.shelf.live_drains() {
            tokio::select! {
                biased;
                () = self.shelf.drain.has_read(begun.reads) => {}
                _ = self.outcome_of(id) => {}
            }
        }
    }

    /// Returns once nothing goes on beside the agent, also when nobody asked for what the last daemon left.
    pub(super) async fn all_beside_end(&self) {
        for id in self.shelf.live_tasks(true) {
            let _ = self.outcome_of(id).await;
        }
    }

    async fn outcome_of(&self, id: TaskId) -> Result<TaskOutcome> {
        let Drives { session, shelf, .. } = self;
        let ended = session.wait_for_task(id).await;
        if let Err(err) = &ended {
            shelf.over.replace(Some(err.to_string()));
        }
        shelf.has_ended(id);
        let ended = ended?;
        if let TaskOutcome::Faulted { .. } | TaskOutcome::Failed { .. } = &ended {
            let position = shelf.kept.lock().await.head().position;
            (shelf.hands().tell)(position);
        }
        Ok(ended)
    }

    /// Returns once the task has ended, with the error that it failed with.
    async fn end_of(&self, id: TaskId) -> Result<()> {
        let ended = self.outcome_of(id).await;
        let failed = self.shelf.failed.borrow_mut().remove(&id);
        match ended? {
            TaskOutcome::Completed { .. } => Ok(()),
            TaskOutcome::Faulted { error } | TaskOutcome::Failed { error, .. } => {
                Err(failed.unwrap_or_else(|| error.message.into()))
            }
            TaskOutcome::Aborted { .. } | TaskOutcome::Orphaned { .. } => Err(Interrupted.into()),
        }
    }
}
