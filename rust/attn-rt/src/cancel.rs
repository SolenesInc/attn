use std::any::Any;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::clock::{ContextHold, FuncTimer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CtxError {
    Canceled,
    DeadlineExceeded,
    Cause(String),
}

impl std::fmt::Display for CtxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CtxError::Canceled => f.write_str("context canceled"),
            CtxError::DeadlineExceeded => f.write_str("context deadline exceeded"),
            CtxError::Cause(cause) => f.write_str(cause),
        }
    }
}

impl std::error::Error for CtxError {}

#[derive(Clone)]
pub struct CancelCtx(Arc<Node>);

struct Node {
    token: CancellationToken,
    ended: OnceLock<Ended>,
    enforced: Option<Instant>,
    shown: Option<Instant>,
    parent: Option<CancelCtx>,
    carried: Carried,
}

/// What every context made from another keeps of it.
#[derive(Clone, Default)]
struct Carried {
    hold: Option<Arc<ContextHold>>,
    mark: Option<&'static str>,
    value: Option<Arc<dyn Any + Send + Sync>>,
}

#[derive(Clone)]
struct Ended {
    cause: CtxError,
    at: Instant,
}

impl Default for CancelCtx {
    fn default() -> CancelCtx {
        CancelCtx::background()
    }
}

/// Go's cancel function, called by dropping it. It owns the timer of a limit that runs on a step clock.
#[must_use = "dropping it cancels the context"]
pub struct CancelGuard {
    ctx: CancelCtx,
    limit: Mutex<Option<FuncTimer>>,
}

impl CancelGuard {
    pub fn cancel(&self) {
        self.cancel_cause(CtxError::Canceled);
    }

    pub fn cancel_cause(&self, cause: CtxError) {
        let limit = self.limit.lock().take();
        drop(limit);
        self.ctx.cancel_cause(cause);
    }

    pub(crate) fn owning(self, limit: FuncTimer) -> CancelGuard {
        *self.limit.lock() = Some(limit);
        self
    }
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn earliest(mine: Option<Instant>, asked: Option<Instant>) -> Option<Instant> {
    mine.into_iter().chain(asked).min()
}

impl CancelCtx {
    pub fn background() -> CancelCtx {
        CancelCtx::alone(Carried::default())
    }

    fn alone(carried: Carried) -> CancelCtx {
        CancelCtx(Arc::new(Node {
            token: CancellationToken::new(),
            ended: OnceLock::new(),
            enforced: None,
            shown: None,
            parent: None,
            carried,
        }))
    }

    fn child(&self, enforced: Option<Instant>, shown: Option<Instant>) -> (CancelCtx, CancelGuard) {
        let ctx = CancelCtx(Arc::new(Node {
            token: self.0.token.child_token(),
            ended: OnceLock::new(),
            enforced: earliest(self.0.enforced, enforced),
            shown: earliest(self.0.shown, shown),
            parent: Some(self.clone()),
            carried: self.0.carried.clone(),
        }));
        (
            ctx.clone(),
            CancelGuard {
                ctx,
                limit: Mutex::default(),
            },
        )
    }

    pub fn with_cancel(&self) -> (CancelCtx, CancelGuard) {
        self.child(None, None)
    }

    pub fn with_timeout(&self, limit: Duration) -> (CancelCtx, CancelGuard) {
        #[expect(
            clippy::disallowed_methods,
            reason = "a context keeps the real deadline of a socket, a process or a file; Clock::with_timeout makes one that steps"
        )]
        let at = Some(Instant::now() + limit);
        self.child(at, at)
    }

    /// For a limit that another clock keeps: deadline shows it, and that clock cancels the context.
    #[expect(
        clippy::disallowed_methods,
        reason = "a context keeps the real deadline of a socket, a process or a file; Clock::with_timeout makes one that steps"
    )]
    pub(crate) fn with_shown_deadline(&self, limit: Duration) -> (CancelCtx, CancelGuard) {
        self.child(None, Some(Instant::now() + limit))
    }

    pub fn without_cancel(&self) -> CancelCtx {
        CancelCtx::alone(self.0.carried.clone())
    }

    /// Go's context.WithValue for one fact about the caller. Every context made from this one keeps it.
    pub fn marked(&self, mark: &'static str) -> CancelCtx {
        self.with(Carried {
            mark: Some(mark),
            ..self.0.carried.clone()
        })
    }

    pub fn mark(&self) -> Option<&'static str> {
        self.0.carried.mark
    }

    /// Go's context.WithValue for what the caller is. A context carries one value, and every context made from this one
    /// keeps it.
    pub fn with_value<T: Any + Send + Sync>(&self, value: Arc<T>) -> CancelCtx {
        self.with(Carried {
            value: Some(value),
            ..self.0.carried.clone()
        })
    }

    pub fn value<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.0.carried.value.clone()?.downcast().ok()
    }

    /// The same context, whose work holds the step clock.
    pub(crate) fn holding(&self, hold: Arc<ContextHold>) -> CancelCtx {
        self.with(Carried {
            hold: Some(hold),
            ..self.0.carried.clone()
        })
    }

    fn with(&self, carried: Carried) -> CancelCtx {
        CancelCtx(Arc::new(Node {
            token: self.0.token.child_token(),
            ended: OnceLock::new(),
            enforced: self.0.enforced,
            shown: self.0.shown,
            parent: Some(self.clone()),
            carried,
        }))
    }

    pub(crate) fn hold(&self) -> Option<&Arc<ContextHold>> {
        self.0.carried.hold.as_ref()
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.0.shown
    }

    pub fn cancel(&self) {
        self.cancel_cause(CtxError::Canceled);
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a context keeps the real deadline of a socket, a process or a file; Clock::with_timeout makes one that steps"
    )]
    pub fn cancel_cause(&self, cause: CtxError) {
        if self.ended().is_none() {
            self.settle(Ended {
                cause,
                at: Instant::now(),
            });
        }
    }

    /// Fires on cancellation, and on a deadline only once someone has seen it pass. Only a lifetime, which has no
    /// deadline, hands it out.
    pub(crate) fn token(&self) -> &CancellationToken {
        &self.0.token
    }

    /// The first cause, for good. A deadline that passed before the parent ended wins, whenever it is first read. At the
    /// same instant the parent wins, as it does in Go for a context made under a parent that has ended.
    /// Whether both are one context, so that they end together.
    pub fn is(&self, other: &CancelCtx) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn err(&self) -> Option<CtxError> {
        self.ended().map(|ended| ended.cause.clone())
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a context keeps the real deadline of a socket, a process or a file; Clock::with_timeout makes one that steps"
    )]
    fn ended(&self) -> Option<&Ended> {
        if let Some(ended) = self.0.ended.get() {
            return Some(ended);
        }
        let inherited = self.0.parent.as_ref().and_then(CancelCtx::ended).cloned();
        let overdue = self
            .0
            .enforced
            .filter(|at| Instant::now() >= *at)
            .map(|at| Ended {
                cause: CtxError::DeadlineExceeded,
                at,
            });
        let first = inherited
            .into_iter()
            .chain(overdue)
            .min_by_key(|ended| ended.at)?;
        Some(self.settle(first))
    }

    fn settle(&self, ended: Ended) -> &Ended {
        let kept = self.0.ended.get_or_init(|| ended);
        self.0.token.cancel();
        kept
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a context keeps the real deadline of a socket, a process or a file; Clock::with_timeout makes one that steps"
    )]
    pub async fn done(&self) -> CtxError {
        match self.0.enforced {
            None => self.0.token.cancelled().await,
            Some(at) => {
                tokio::select! {
                    () = self.0.token.cancelled() => {}
                    () = tokio::time::sleep_until(at) => {}
                }
            }
        }
        self.err().unwrap_or(CtxError::DeadlineExceeded)
    }

    /// Drops wait when the context ends. Pass one read, write or wait whose loss the caller handles, never work that saves.
    pub async fn wait<T>(&self, wait: impl Future<Output = T>) -> Result<T, CtxError> {
        tokio::select! {
            biased;
            err = self.done() => Err(err),
            value = wait => Ok(value),
        }
    }
}
