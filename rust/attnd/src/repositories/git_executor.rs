use std::collections::{HashMap, VecDeque};

use attn_git::git::Client;
use attn_git::{Cause, Error, Result};
use attn_rt::{CancelCtx, CtxError};
use parking_lot::Mutex;
use tokio::sync::oneshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitLane {
    Interactive,
    Deferred,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitTaskKind {
    Picker,
    RepositoryInfo,
    Branch,
    SessionIdentity,
    WorktreeObserve,
    WorktreeMutation,
    Reopen,
    Delegation,
    Garden,
    Automation,
    FileIndex,
    SeedFile,
    PluginInstall,
    Review,
}

/// What a call to git is for, and whether somebody waits for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitTask {
    pub kind: GitTaskKind,
    pub lane: GitLane,
}

impl GitTask {
    pub const fn interactive(kind: GitTaskKind) -> GitTask {
        GitTask {
            kind,
            lane: GitLane::Interactive,
        }
    }

    pub const fn deferred(kind: GitTaskKind) -> GitTask {
        GitTask {
            kind,
            lane: GitLane::Deferred,
        }
    }
}

pub struct GitExecutorConfig {
    pub max_active: usize,
    pub max_deferred_active: usize,
    pub interactive_burst: usize,
    pub max_queued_interactive: usize,
    pub max_queued_deferred: usize,
}

pub const PRODUCTION: GitExecutorConfig = GitExecutorConfig {
    max_active: 6,
    max_deferred_active: 3,
    interactive_burst: 3,
    max_queued_interactive: 64,
    max_queued_deferred: 128,
};

/// Go's ErrGitQueueSaturated, by name.
pub const QUEUE_SATURATED: &str = "git queue saturated";
/// Go's ErrNestedGitExecution. A call inside another would wait for a place that the other one keeps.
pub const NESTED: &str = "nested git execution";
/// Go's ErrGitExecutorClosed, as the cause of the contexts that it ends.
pub const CLOSED: &str = "git executor closed";

const RUNNING_IN_THE_EXECUTOR: &str = "git execution";

/// Every git that the daemon starts runs in one of its places, and what somebody waits for goes first.
pub struct GitExecutor {
    config: GitExecutorConfig,
    root: CancelCtx,
    queues: Mutex<Queues>,
}

#[derive(Default)]
struct Queues {
    next: u64,
    interactive: VecDeque<Queued>,
    deferred: VecDeque<Queued>,
    running: HashMap<u64, GitLane>,
    interactive_since_deferred: usize,
    closed: Option<CtxError>,
}

struct Queued {
    id: u64,
    admit: oneshot::Sender<Result<(), CtxError>>,
}

impl Queues {
    fn lane(&mut self, lane: GitLane) -> &mut VecDeque<Queued> {
        match lane {
            GitLane::Interactive => &mut self.interactive,
            GitLane::Deferred => &mut self.deferred,
        }
    }

    fn dispatch(&mut self, config: &GitExecutorConfig) {
        while self.running.len() < config.max_active {
            let deferred = self.running.values().filter(|l| **l == GitLane::Deferred);
            let can_run_deferred =
                !self.deferred.is_empty() && deferred.count() < config.max_deferred_active;
            let interactive_first =
                !can_run_deferred || self.interactive_since_deferred < config.interactive_burst;
            if interactive_first && let Some(next) = self.interactive.pop_front() {
                self.interactive_since_deferred += 1;
                self.admit(next, GitLane::Interactive);
            } else if can_run_deferred && let Some(next) = self.deferred.pop_front() {
                self.interactive_since_deferred = 0;
                self.admit(next, GitLane::Deferred);
            } else {
                return;
            }
        }
    }

    fn admit(&mut self, queued: Queued, lane: GitLane) {
        self.running.insert(queued.id, lane);
        let _ = queued.admit.send(Ok(()));
    }

    /// True when it was still waiting.
    fn stop_waiting(&mut self, id: u64, lane: GitLane) -> bool {
        let queue = self.lane(lane);
        let waiting = queue.iter().position(|queued| queued.id == id);
        waiting.and_then(|at| queue.remove(at)).is_some()
    }

    fn leave(&mut self, id: u64, lane: GitLane, config: &GitExecutorConfig) {
        self.stop_waiting(id, lane);
        self.running.remove(&id);
        self.dispatch(config);
    }
}

/// A place in a queue, or in what runs. Dropping it gives the place to the next.
struct Place<'a> {
    of: &'a GitExecutor,
    id: u64,
    lane: GitLane,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut queues = self.of.queues.lock();
        queues.leave(self.id, self.lane, &self.of.config);
    }
}

impl GitExecutor {
    pub fn new(config: GitExecutorConfig) -> GitExecutor {
        assert!(config.max_active >= 2);
        assert!((1..config.max_active).contains(&config.max_deferred_active));
        assert!(config.interactive_burst > 0);
        assert!(config.max_queued_interactive > 0 && config.max_queued_deferred > 0);
        GitExecutor {
            config,
            root: CancelCtx::background(),
            queues: Mutex::default(),
        }
    }

    /// Runs `run` once there is a place for it. Its context ends with the caller's, with the same cause, and it is awaited
    /// to its end all the same.
    pub async fn run<T, F: Future<Output = Result<T>> + Send>(
        &self,
        ctx: &CancelCtx,
        task: GitTask,
        run: impl FnOnce(CancelCtx, Client) -> F,
    ) -> Result<T> {
        if ctx.mark() == Some(RUNNING_IN_THE_EXECUTOR) {
            return Err(Error::caused(NESTED, Cause::Named(NESTED)));
        }
        if let Some(ended) = ctx.err() {
            return Err(Error::ended(ended));
        }
        let (place, mut admitted) = self.enqueue(task.lane)?;
        let answer = tokio::select! {
            answer = &mut admitted => answer,
            ended = ctx.done() => {
                let waited = self.queues.lock().stop_waiting(place.id, task.lane);
                if waited {
                    return Err(Error::ended(ended));
                }
                admitted.await
            }
        };
        answer
            .unwrap_or(Err(CtxError::Canceled))
            .map_err(Error::ended)?;
        let (run_ctx, cancel) = self.root.with_cancel();
        let run_ctx = run_ctx.marked(RUNNING_IN_THE_EXECUTOR);
        let mut work = std::pin::pin!(run(run_ctx, Client));
        tokio::select! {
            biased;
            ended = ctx.done() => {
                cancel.cancel_cause(ended);
                work.await
            }
            done = &mut work => done,
        }
    }

    fn enqueue(
        &self,
        lane: GitLane,
    ) -> Result<(Place<'_>, oneshot::Receiver<Result<(), CtxError>>)> {
        let mut queues = self.queues.lock();
        if let Some(closed) = &queues.closed {
            return Err(Error::ended(closed.clone()));
        }
        let (limit, name) = match lane {
            GitLane::Interactive => (self.config.max_queued_interactive, "interactive"),
            GitLane::Deferred => (self.config.max_queued_deferred, "deferred"),
        };
        if queues.lane(lane).len() >= limit {
            return Err(Error::caused(
                format!("git {name} queue saturated at {limit}"),
                Cause::Named(QUEUE_SATURATED),
            ));
        }
        queues.next += 1;
        let id = queues.next;
        let (admit, admitted) = oneshot::channel();
        queues.lane(lane).push_back(Queued { id, admit });
        queues.dispatch(&self.config);
        Ok((Place { of: self, id, lane }, admitted))
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the daemon exits without closing its parts")
    )]
    pub fn close(&self, cause: CtxError) {
        let mut queues = self.queues.lock();
        if queues.closed.is_some() {
            return;
        }
        queues.closed = Some(cause.clone());
        self.root.cancel_cause(cause.clone());
        let interactive = std::mem::take(&mut queues.interactive);
        let deferred = std::mem::take(&mut queues.deferred);
        for queued in interactive.into_iter().chain(deferred) {
            let _ = queued.admit.send(Err(cause.clone()));
        }
    }

    pub async fn repository_origin(&self, task: GitTask, repository: &str) -> String {
        let ctx = CancelCtx::background();
        let origin = self.run(&ctx, task, |ctx, client| async move {
            Ok(client.repository_origin(&ctx, repository).await)
        });
        origin.await.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFERRED: GitTask = GitTask::deferred(GitTaskKind::Garden);
    const INTERACTIVE: GitTask = GitTask::interactive(GitTaskKind::Picker);

    fn executor(max_active: usize, max_deferred_active: usize) -> GitExecutor {
        GitExecutor::new(GitExecutorConfig {
            max_active,
            max_deferred_active,
            ..PRODUCTION
        })
    }

    #[tokio::test]
    async fn deferred_work_leaves_places_for_what_somebody_waits_for() {
        let git = executor(2, 1);
        let ctx = CancelCtx::background();
        let end = CancelCtx::background();
        let hold = |_: CancelCtx, _: Client| async {
            end.done().await;
            Ok(())
        };
        let mut first = std::pin::pin!(git.run(&ctx, DEFERRED, hold));
        let mut second = std::pin::pin!(git.run(&ctx, DEFERRED, hold));
        assert!(futures_util::poll!(&mut first).is_pending());
        assert!(futures_util::poll!(&mut second).is_pending());
        assert_eq!(git.queues.lock().deferred.len(), 1);
        git.run(&ctx, INTERACTIVE, |_, _| async { Ok(()) })
            .await
            .unwrap();
        end.cancel();
        first.await.unwrap();
        second.await.unwrap();
        assert!(git.queues.lock().running.is_empty());
    }

    #[tokio::test]
    async fn interactive_work_lets_deferred_work_in_after_a_burst() {
        let git = executor(2, 1);
        let ctx = CancelCtx::background();
        let end = CancelCtx::background();
        let hold = |_: CancelCtx, _: Client| async {
            end.done().await;
            Ok(())
        };
        let mut holding = [
            Box::pin(git.run(&ctx, INTERACTIVE, hold)),
            Box::pin(git.run(&ctx, INTERACTIVE, hold)),
        ];
        for held in &mut holding {
            assert!(futures_util::poll!(held).is_pending());
        }
        let run = |task| Box::pin(git.run(&ctx, task, |_, _| async { Ok(()) }));
        let mut waiting = [run(INTERACTIVE), run(INTERACTIVE), run(DEFERRED)];
        for one in &mut waiting {
            assert!(futures_util::poll!(one).is_pending());
        }
        end.cancel();
        futures_util::future::join_all(holding).await;
        {
            let queues = git.queues.lock();
            assert!(
                queues.deferred.is_empty(),
                "three interactive ones came before it"
            );
            assert_eq!(queues.interactive.len(), 1);
        }
        for done in futures_util::future::join_all(waiting).await {
            done.unwrap();
        }
    }

    #[tokio::test]
    async fn a_caller_that_leaves_ends_what_runs_with_its_cause_and_gives_its_place_back() {
        let git = executor(2, 1);
        let ctx = CancelCtx::background();
        let mut run =
            std::pin::pin!(git.run(
                &ctx,
                INTERACTIVE,
                |ctx, _| async move { Ok(ctx.done().await) }
            ));
        assert!(futures_util::poll!(&mut run).is_pending());
        let gone = CtxError::Cause("the caller left".into());
        ctx.cancel_cause(gone.clone());
        assert_eq!(run.await.unwrap(), gone);
        {
            let ctx = CancelCtx::background();
            let mut dropped =
                Box::pin(git.run(
                    &ctx,
                    INTERACTIVE,
                    |ctx, _| async move { Ok(ctx.done().await) },
                ));
            assert!(futures_util::poll!(&mut dropped).is_pending());
            assert_eq!(git.queues.lock().running.len(), 1);
        }
        assert!(git.queues.lock().running.is_empty());
    }

    #[tokio::test]
    async fn closing_ends_what_runs_and_what_waits() {
        let git = executor(2, 1);
        let ctx = CancelCtx::background();
        let hold =
            |ctx: CancelCtx, _: Client| async move { Err::<(), _>(Error::ended(ctx.done().await)) };
        let mut runs = std::pin::pin!(git.run(&ctx, DEFERRED, hold));
        let mut waits = std::pin::pin!(git.run(&ctx, DEFERRED, hold));
        assert!(futures_util::poll!(&mut runs).is_pending());
        assert!(futures_util::poll!(&mut waits).is_pending());
        git.close(CtxError::Cause(CLOSED.into()));
        assert!(runs.await.unwrap_err().ended_by(CLOSED));
        assert!(waits.await.unwrap_err().ended_by(CLOSED));
        let late = git.run(&ctx, INTERACTIVE, |_, _| async { Ok(()) });
        assert!(late.await.unwrap_err().ended_by(CLOSED));
    }

    #[tokio::test]
    async fn a_call_inside_another_is_refused_instead_of_waiting_for_itself() {
        let git = executor(2, 1);
        let ctx = CancelCtx::background();
        let nested = git.run(&ctx, INTERACTIVE, |ctx, _| async {
            let kept = { ctx }.without_cancel();
            git.run(&kept, INTERACTIVE, |_, _| async { Ok(()) }).await
        });
        assert!(nested.await.unwrap_err().is_named(NESTED));
    }
}
