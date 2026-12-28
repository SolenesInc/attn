//! What a chat does for its agent, as tasks of the chat's session. The kernel runs a task on the thread that has the sessions, and
//! the work of a step runs on the daemon's own threads.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use attn_rt::{clock, panics};
use attnx_kernel::{
    ROOT_CONVERSATION, Run, Runner, ScanOrder, Session, SessionError, Step, Task, TaskError,
    TaskId, TaskOutcome, TaskOwner, TaskQuery, TaskRecord, TaskState, Tasks, Tx,
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, oneshot};
use tokio::task::JoinHandle;

use super::session::{Commits, Kept};
use super::{Batch, Head, Mark, Result};
use crate::Error;
use crate::error::errors;

errors! {
    Interrupted = "chatlog: the step of the chat was cut off";
}

/// Reads on in an agent's journal, one batch in each turn.
pub trait Drain: Send + Sync {
    fn drain(self: Arc<Self>, turn: Turn) -> BoxFuture<'static, Result<(), Error>>;
}

/// One step of a drain. An error, or a panic, ends the open run as failed. The next turn begins once this one's work has ended.
pub struct Turn {
    pub from: Mark,
    commits: mpsc::UnboundedSender<Commit>,
}

struct Commit {
    batch: Batch,
    next: Option<i64>,
    answer: oneshot::Sender<Result<Head>>,
}

impl Turn {
    /// Commits the batch together with the place in the journal that the next turn reads from. Without one the drain is done.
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

/// How a drain ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drained {
    Done,
    /// A step failed. The log has the run's end, and takes no more of that journal.
    Failed(String),
    /// A step failed, and the log could not take the run's end either.
    Unsettled(String),
}

/// A chat's log, for the work on it that comes from outside and for the tasks of its session.
pub(super) struct Shelf {
    pub kept: Arc<Mutex<Kept>>,
    /// The log while the kernel can settle a task. A settlement runs inside a commit, where it cannot wait for the log: who has
    /// the log can wait for that commit.
    lent: RefCell<Option<OwnedMutexGuard<Kept>>>,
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
}

/// Work on the daemon's threads that ends with the step that waits for it.
struct Beside<T>(JoinHandle<T>);

impl<T> Drop for Beside<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Stores a change in the commit that takes a task to its next step.
struct Stepping<'a>(&'a Run<DrainTask>, Option<i64>);

fn step_to(next: Option<i64>) -> Step<DrainTask> {
    next.map_or(Step::Done(()), Step::Go)
}

impl Commits for Stepping<'_> {
    async fn store<T>(
        self,
        change: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let mut made = None;
        let steps = self.0.commit(async |tx| {
            made = Some(change(tx).await?);
            Ok::<_, SessionError>(step_to(self.1))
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

struct DrainTask {
    shelf: Rc<Shelf>,
    tell: Tell,
    runtime: Handle,
    work: Arc<dyn Drain>,
}

impl DrainTask {
    async fn commit(&self, run: &Run<Self>, commit: Commit) {
        let Commit {
            batch,
            next,
            answer,
        } = commit;
        let mut kept = self.shelf.kept.lock().await;
        let done = kept.change_in(Stepping(run, next), async |kept| kept.commit(batch).await);
        let stored = match done.await {
            Ok((head, None)) => {
                let steps = run.commit(async |_| Ok::<_, SessionError>(step_to(next)));
                steps.await.map(|()| head).map_err(Error::from)
            }
            done => done.map(|(head, _)| head),
        };
        drop(kept);
        if let Ok(head) = &stored {
            (self.tell)(head.position);
        }
        let _ = answer.send(stored);
    }

    async fn turn(&self, run: &Run<Self>, offset: i64) -> Result<()> {
        let (send, mut commits) = mpsc::unbounded_channel();
        let turn = Turn {
            from: Mark {
                host: run.input().journal.clone(),
                offset,
            },
            commits: send,
        };
        let work = panics::catch_in(self.work.clone().drain(turn));
        #[expect(
            clippy::disallowed_methods,
            reason = "it ends with the step that waits for it"
        )]
        let mut work = Beside(self.runtime.spawn(work));
        let mut has_stepped = false;
        while let Some(commit) = commits.recv().await {
            self.commit(run, commit).await;
            has_stepped = true;
        }
        match (&mut work.0).await {
            Ok(Ok(done)) => done?,
            Ok(Err(panicked)) => return Err(panicked.into()),
            Err(_) => return Err(Interrupted.into()),
        }
        if !has_stepped {
            run.commit(async |_| Ok::<_, SessionError>(Step::Done(())))
                .await?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct DrainInput {
    journal: String,
    offset: i64,
}

impl Task for DrainTask {
    const KIND: &'static str = "chat.drain";
    const VERSION: u32 = 1;
    type Input = DrainInput;
    type Checkpoint = i64;
    type Output = ();

    fn start(input: &DrainInput) -> i64 {
        input.offset
    }

    async fn run(&self, run: &Run<Self>, offset: i64) -> Result<(), TaskError> {
        self.shelf.take_back();
        let done = self.turn(run, offset).await;
        if done.is_err() {
            self.shelf.lend().await;
        }
        done.map_err(|err| TaskError::new(err.to_string()))
    }

    async fn abort(&self, run: &Run<Self>, _: i64) -> Result<(), TaskError> {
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
        let input = DrainInput::deserialize(&task.input).map_err(|err| refused(err.to_string()))?;
        let lent = self.shelf.lent.take();
        let mut kept = lent.ok_or_else(|| refused("the chat's log is in use".into()))?;
        let at = clock::process().now();
        let at = at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let settled = kept.change_in(Settling(tx), async |kept| {
            let at = at.as_millis() as i64;
            kept.give_up(&input.journal, &error.message, at).await
        });
        let settled = settled.await;
        self.shelf.lent.replace(Some(kept));
        settled.map(drop).map_err(|err| refused(err.to_string()))
    }
}

async fn live_drain(session: &Session) -> Result<Option<TaskId>> {
    let query = TaskQuery {
        kind: Some(DrainTask::KIND.into()),
        order: Some(ScanOrder::Descending),
        ..TaskQuery::default()
    };
    let newest = session.read(|records| records.scan_tasks(query, 1, None));
    let newest = newest.await?.items.into_iter().next();
    let live = newest.filter(|task| !matches!(task.state, TaskState::Terminal { .. }));
    Ok(live.map(|task| task.id))
}

/// Reads the journal from that place to its end, or goes on with the drain that the last daemon left.
pub(super) async fn drain(
    session: Session,
    shelf: Rc<Shelf>,
    tell: Tell,
    from: Mark,
    runtime: Handle,
    work: Arc<dyn Drain>,
) -> Result<Drained> {
    let left = live_drain(&session).await?;
    let id = match left {
        Some(id) => {
            shelf.lend().await;
            id
        }
        None => {
            shelf.take_back();
            let input = DrainInput {
                journal: from.host,
                offset: from.offset,
            };
            let owner = TaskOwner::Conversation(ROOT_CONVERSATION);
            let create = async |tx: &mut Tx<'_>| tx.create_task::<DrainTask>(owner, input).await;
            session.commit(create).await?
        }
    };
    let task = DrainTask {
        shelf: shelf.clone(),
        tell: tell.clone(),
        runtime,
        work,
    };
    let runner = Runner::new(session.clone(), Tasks::default().with(task));
    let driven = panics::catch_in(runner.drive()).await;
    let position = shelf.lent.take().map(|kept| kept.head().position);
    driven??;
    if let Some(position) = position {
        tell(position);
    }
    Ok(match session.wait_for_task(id).await? {
        TaskOutcome::Faulted { error } => {
            let ended = shelf.kept.lock().await.head();
            match ended.journal_ended == ended.journal.host {
                true => Drained::Failed(error.message),
                false => Drained::Unsettled(error.message),
            }
        }
        _ => Drained::Done,
    })
}
