//! What a chat does for its agent, as tasks of the chat's session. The kernel runs a task on the thread that has the sessions, and
//! the work of a step runs on the daemon's own threads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use attn_rt::{clock, panics};
use attnx_kernel::{
    ROOT_CONVERSATION, Run, Runner, Session, SessionError, Step, Task, TaskError, TaskId,
    TaskOutcome, TaskOwner, TaskQuery, TaskRecord, TaskStatus, Tasks, Tx,
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, oneshot};
use tokio::task::JoinHandle;

use super::kernel::Checkpoints;
use super::session::{Commits, Kept};
use super::{Batch, Head, Mark, Result};
use crate::Error;
use crate::error::errors;

errors! {
    Interrupted = "chatlog: the step of the chat was cut off";
}

/// What the tasks of a chat do outside of its log.
pub trait AgentWork: Send + Sync {
    /// Reads on in the agent's journal, one batch in each turn, until a turn commits nothing. An error, or a panic, ends the
    /// open run as failed and takes no more of that journal.
    fn drain(self: Arc<Self>, turn: TaskStep) -> BoxFuture<'static, Result<(), Error>>;

    /// Starts the agent with that id, or finds it running, and commits its journal.
    fn start(
        self: Arc<Self>,
        agent: String,
        turn: TaskStep,
    ) -> BoxFuture<'static, Result<(), Error>>;

    /// Has the host end the agent with that journal.
    fn stop(self: Arc<Self>, journal: String) -> BoxFuture<'static, Result<(), Error>>;
}

/// One step of a task. The next one begins once this one's work has ended.
pub struct TaskStep {
    /// Where a drain reads on.
    pub from: Mark,
    commits: mpsc::UnboundedSender<Commit>,
}

struct Commit {
    batch: Batch,
    next: Option<i64>,
    answer: oneshot::Sender<Result<Head>>,
}

impl TaskStep {
    /// Commits the batch together with the place in the journal that the next turn reads from. Without one the task is done.
    pub async fn commit(self, batch: Batch, next: Option<i64>) -> Result<Head> {
        let (answer, answered) = oneshot::channel();
        let commit = Commit {
            batch,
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
}

impl Asked {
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

/// A chat's log, for the work on it that comes from outside and for the tasks of its session.
pub(super) struct Shelf {
    pub kept: Arc<Mutex<Kept>>,
    /// The log while the kernel can settle a drain. A settlement runs inside a commit, where it cannot wait for the log: who
    /// has the log can wait for that commit.
    lent: RefCell<Option<OwnedMutexGuard<Kept>>>,
    /// The tasks that have not ended, once they were read.
    live: RefCell<Option<Vec<(TaskId, Asked)>>>,
    failed: RefCell<HashMap<TaskId, Error>>,
    over: RefCell<Option<String>>,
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
            live: RefCell::default(),
            failed: RefCell::default(),
            over: RefCell::default(),
        }
    }

    async fn lend(&self) {
        if self.lent.borrow().is_none() {
            let kept = self.kept.clone().lock_owned().await;
            self.lent.replace(Some(kept));
        }
    }

    fn take_back(&self) {
        self.lent.take();
    }

    pub(super) fn has_live_tasks(&self) -> bool {
        self.live
            .borrow()
            .as_ref()
            .is_some_and(|live| !live.is_empty())
    }

    pub(super) fn has_live_drain(&self) -> bool {
        let live = self.live.borrow();
        let mut live = live.iter().flatten();
        live.any(|(_, asked)| matches!(asked, Asked::Drain { .. }))
    }

    /// Why the session ended while a task went on in it.
    pub(super) fn over(&self) -> Option<String> {
        self.over.borrow().clone()
    }

    /// Finds the tasks that the last daemon left. The kernel can settle one of them before any step of it runs.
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
        if self.has_live_drain() {
            self.lend().await;
        }
        Ok(())
    }

    fn live_for(&self, asked: &Asked) -> Option<TaskId> {
        let live = self.live.borrow();
        let mut live = live.iter().flatten();
        live.find(|(_, other)| asked.is_met_by(other))
            .map(|(id, _)| *id)
    }

    /// The starts and stops, which end by themselves. A drain is for the one that follows the agent to wait for.
    fn live_effects(&self) -> Vec<TaskId> {
        let live = self.live.borrow();
        let effects = live
            .iter()
            .flatten()
            .filter(|(_, asked)| !matches!(asked, Asked::Drain { .. }));
        effects.map(|(id, _)| *id).collect()
    }

    fn live_drains(&self) -> Vec<TaskId> {
        let live = self.live.borrow();
        let drains = live
            .iter()
            .flatten()
            .filter(|(_, asked)| matches!(asked, Asked::Drain { .. }));
        drains.map(|(id, _)| *id).collect()
    }

    fn has_ended(&self, id: TaskId) {
        if let Some(live) = &mut *self.live.borrow_mut() {
            live.retain(|(other, _)| *other != id);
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
    pub tell: Tell,
    pub runtime: Handle,
    pub work: Arc<dyn AgentWork>,
}

struct AgentTask(Drives);

impl AgentTask {
    /// True when the commit took the task on.
    async fn commit(&self, run: &Run<Self>, at: Reached, commit: Commit) -> bool {
        let Commit {
            batch,
            next,
            answer,
        } = commit;
        let step = next.map_or(Step::Done(()), |offset| {
            Step::Go(Reached {
                offset,
                steps: at.steps + 1,
            })
        });
        let mut kept = self.0.shelf.kept.lock().await;
        let stored = kept.change_in(Stepping(run, step), async |kept| kept.commit(batch).await);
        let stored = stored.await;
        drop(kept);
        let position = stored.as_ref().ok().and_then(|(_, position)| *position);
        if let Some(position) = position {
            (self.0.tell)(position);
        }
        let _ = answer.send(stored.map(|(head, _)| head));
        self.0.checkpoints.run_when_due().await;
        position.is_some()
    }

    async fn step(&self, run: &Run<Self>, at: Reached) -> Result<()> {
        let (send, mut commits) = mpsc::unbounded_channel();
        let turn = move |journal: &str| TaskStep {
            from: Mark {
                host: journal.into(),
                offset: at.offset,
            },
            commits: send,
        };
        let work = self.0.work.clone();
        let work = match run.input() {
            Asked::Drain { journal, .. } => work.drain(turn(journal)),
            Asked::Start { agent } => work.start(agent.clone(), turn("")),
            Asked::Stop { journal } => {
                drop(turn);
                work.stop(journal.clone())
            }
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "it ends with the step that waits for it"
        )]
        let mut work = Beside(self.0.runtime.spawn(panics::catch_in(work)));
        let (mut has_stepped, mut reached) = (false, at.offset);
        while let Some(commit) = commits.recv().await {
            reached = commit.next.unwrap_or(reached);
            has_stepped = self.commit(run, at, commit).await;
        }
        match (&mut work.0).await {
            Ok(Ok(done)) => done?,
            Ok(Err(panicked)) => return Err(panicked.into()),
            Err(_) => return Err(Interrupted.into()),
        }
        if !has_stepped {
            let step = match reached > at.offset {
                true => Step::Go(Reached {
                    offset: reached,
                    steps: at.steps + 1,
                }),
                false => Step::Done(()),
            };
            run.commit(async |_| Ok::<_, SessionError>(step)).await?;
        }
        Ok(())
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
            Asked::Start { .. } | Asked::Stop { .. } => 0,
        };
        Reached { offset, steps: 0 }
    }

    async fn run(&self, run: &Run<Self>, at: Reached) -> Result<(), TaskError> {
        let drains = matches!(run.input(), Asked::Drain { .. });
        if drains {
            self.0.shelf.take_back();
        }
        let Err(err) = self.step(run, at).await else {
            return Ok(());
        };
        let error = TaskError::new(err.to_string());
        self.0.shelf.failed.borrow_mut().insert(run.id(), err);
        if drains {
            self.0.shelf.lend().await;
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
        let Asked::Drain { journal, .. } = asked else {
            return Ok(());
        };
        let lent = self.0.shelf.lent.take();
        let mut kept = lent.ok_or_else(|| refused("the chat's log is in use".into()))?;
        let at = clock::process().now();
        let at = at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let settled = kept.change_in(Settling(tx), async |kept| {
            let at = at.as_millis() as i64;
            kept.give_up(&journal, &error.message, at).await
        });
        settled
            .await
            .map(drop)
            .map_err(|err| refused(err.to_string()))
    }
}

impl Drives {
    /// Runs the tasks of the session until none can go on.
    pub(super) async fn drive(self) {
        let Drives { session, shelf, .. } = &self;
        let task = AgentTask(self.clone());
        let runner = Runner::new(session.clone(), Tasks::default().with(task));
        let driven = panics::catch_in(runner.drive()).await;
        shelf.take_back();
        let why = match driven {
            Ok(Ok(_)) => return,
            Ok(Err(err)) => err.to_string(),
            Err(panicked) => {
                let _ = session.close().await;
                panicked
            }
        };
        shelf.over.replace(Some(why));
    }

    /// Has a task do what was asked, or one that does it already, and gives each that has to end for it. The answer comes from the task, which needs a drive.
    pub(super) async fn begin(&self, asked: Option<Asked>) -> Result<Vec<TaskId>> {
        let Drives { session, shelf, .. } = self;
        shelf.find_live(session).await?;
        let Some(asked) = asked else {
            return Ok(shelf.live_effects());
        };
        if let Some(id) = shelf.live_for(&asked) {
            return Ok(vec![id]);
        }
        let owner = TaskOwner::Conversation(ROOT_CONVERSATION);
        let input = asked.clone();
        let created =
            session.commit(async |tx: &mut Tx<'_>| tx.create_task::<AgentTask>(owner, input).await);
        let id = created.await?;
        if let Some(live) = &mut *shelf.live.borrow_mut() {
            live.push((id, asked));
        }
        Ok(vec![id])
    }

    pub(super) async fn ends_of(&self, tasks: Vec<TaskId>) -> Result<()> {
        let mut ended = Ok(());
        for id in tasks {
            ended = ended.and(self.end_of(id).await);
        }
        ended
    }

    /// Returns once no drain is live, also when nobody asked for the one that the last daemon left.
    pub(super) async fn drains_end(&self) {
        for id in self.shelf.live_drains() {
            let _ = self.outcome_of(id).await;
        }
    }

    async fn outcome_of(&self, id: TaskId) -> Result<TaskOutcome> {
        let Drives {
            session,
            shelf,
            tell,
            ..
        } = self;
        let ended = session.wait_for_task(id).await;
        if let Err(err) = &ended {
            shelf.over.replace(Some(err.to_string()));
        }
        shelf.has_ended(id);
        let ended = ended?;
        if let TaskOutcome::Faulted { .. } | TaskOutcome::Failed { .. } = &ended {
            let position = shelf.kept.lock().await.head().position;
            tell(position);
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
