use std::marker::PhantomData;
use std::sync::Arc;

use attn_git::{Error, Result};
use attn_rt::{CancelCtx, CancelGuard, CtxError};
use parking_lot::Mutex;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

/// Go's errAutomaticWorktreeCleanupPreempted, as the cause of the context that it ends.
pub const CLEANUP_PREEMPTED: &str = "automatic worktree cleanup preempted";

type WhenIdle = Box<dyn FnOnce() + Send>;

/// Keeps what removes worktrees by itself away from what a user or an agent does with them.
#[derive(Default)]
pub struct WorktreeMaintenance {
    gate: Arc<RwLock<()>>,
    /// Go runs a background removal under `mu`, so whatever begins meanwhile waits for its end.
    background: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    sweep: Option<Sweep>,
    sweep_id: u64,
    holds: usize,
    when_idle: Vec<WhenIdle>,
}

struct Sweep {
    id: u64,
    ctx: CancelCtx,
}

impl State {
    fn take_when_idle(&mut self) -> Vec<WhenIdle> {
        if self.holds > 0 || self.sweep.is_some() {
            return Vec::new();
        }
        std::mem::take(&mut self.when_idle)
    }
}

struct MaintenanceHold(Arc<WorktreeMaintenance>);

impl Drop for MaintenanceHold {
    fn drop(&mut self) {
        let idle = {
            let mut state = self.0.state.lock();
            state.holds -= 1;
            state.take_when_idle()
        };
        idle.into_iter().for_each(|run| run());
    }
}

/// No automatic cleanup removes a worktree while this lives. Take it once: a second one inside it can wait for a removal
/// that waits for the first.
#[must_use = "dropping it lets automatic cleanup remove worktrees again"]
pub struct ForegroundProtection {
    ctx: CancelCtx,
    held: Arc<(OwnedRwLockReadGuard<()>, MaintenanceHold)>,
}

impl ForegroundProtection {
    /// The same protection for a part of the work that has its own end.
    pub fn during(&self, ctx: &CancelCtx) -> ForegroundProtection {
        ForegroundProtection {
            ctx: ctx.clone(),
            held: self.held.clone(),
        }
    }
}

/// The one automatic removal that runs, while nothing holds a `ForegroundProtection`.
#[must_use = "dropping it ends the removal"]
pub struct AutomaticProtection<'sweep> {
    ctx: CancelCtx,
    _gate: OwnedRwLockWriteGuard<()>,
    _hold: Option<MaintenanceHold>,
    /// A sweep that ended first would call what waits for an idle moment while the gate is still held.
    _sweep: PhantomData<&'sweep SweepLease>,
}

/// Either protection: what a function that removes a worktree asks for.
pub trait CleanupProtection: Send + Sync {
    fn ctx(&self) -> &CancelCtx;
    /// Nobody asked for the removal.
    fn automatic(&self) -> bool;
}

impl CleanupProtection for ForegroundProtection {
    fn ctx(&self) -> &CancelCtx {
        &self.ctx
    }

    fn automatic(&self) -> bool {
        false
    }
}

impl CleanupProtection for AutomaticProtection<'_> {
    fn ctx(&self) -> &CancelCtx {
        &self.ctx
    }

    fn automatic(&self) -> bool {
        true
    }
}

fn preempted() -> Error {
    Error::ended(CtxError::Cause(CLEANUP_PREEMPTED.into()))
}

impl WorktreeMaintenance {
    async fn begin_hold(self: &Arc<Self>) -> MaintenanceHold {
        let _no_background = self.background.lock().await;
        let mut state = self.state.lock();
        if let Some(sweep) = &state.sweep {
            sweep
                .ctx
                .cancel_cause(CtxError::Cause(CLEANUP_PREEMPTED.into()));
        }
        state.holds += 1;
        MaintenanceHold(self.clone())
    }

    pub async fn protect_from_automatic_cleanup(
        self: &Arc<Self>,
        ctx: &CancelCtx,
    ) -> ForegroundProtection {
        let hold = self.begin_hold().await;
        ForegroundProtection {
            ctx: ctx.clone(),
            held: Arc::new((self.gate.clone().read_owned().await, hold)),
        }
    }

    pub async fn try_automatic_removal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
    ) -> Result<AutomaticProtection<'static>> {
        let hold = self.begin_hold().await;
        let gate = self.gate.clone().try_write_owned();
        Ok(AutomaticProtection {
            ctx: ctx.clone(),
            _gate: gate.map_err(|_| preempted())?,
            _hold: Some(hold),
            _sweep: PhantomData,
        })
    }

    /// `when_idle` is called once nothing is in the way any more, when something is now.
    pub async fn try_background_removal<T, F: Future<Output = Result<T>> + Send>(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        when_idle: impl FnOnce() + Send + 'static,
        run: impl FnOnce(AutomaticProtection<'static>) -> F,
    ) -> Result<T> {
        let _background = self.background.lock().await;
        let gate = {
            let mut state = self.state.lock();
            let gate = match state.sweep {
                Some(_) => None,
                None => self.gate.clone().try_write_owned().ok(),
            };
            let Some(gate) = gate else {
                state.when_idle.push(Box::new(when_idle));
                return Err(preempted());
            };
            gate
        };
        run(AutomaticProtection {
            ctx: ctx.clone(),
            _gate: gate,
            _hold: None,
            _sweep: PhantomData,
        })
        .await
    }

    pub async fn begin_sweep(self: &Arc<Self>, ctx: &CancelCtx) -> SweepLease {
        let _no_background = self.background.lock().await;
        let (ctx, cancel) = ctx.with_cancel();
        let mut state = self.state.lock();
        state.sweep_id += 1;
        let id = state.sweep_id;
        state.sweep = Some(Sweep {
            id,
            ctx: ctx.clone(),
        });
        SweepLease {
            of: self.clone(),
            id,
            ctx,
            cancel,
        }
    }
}

/// A sweep. Its context ends as soon as anything asks for protection.
pub struct SweepLease {
    of: Arc<WorktreeMaintenance>,
    id: u64,
    ctx: CancelCtx,
    cancel: CancelGuard,
}

impl SweepLease {
    pub fn ctx(&self) -> &CancelCtx {
        &self.ctx
    }

    pub fn try_automatic_removal(&self) -> Result<AutomaticProtection<'_>> {
        let ended = || self.ctx.err().map_or(Ok(()), |err| Err(Error::ended(err)));
        ended()?;
        let gate = self.of.gate.clone().try_write_owned();
        let gate = gate.map_err(|_| preempted())?;
        ended()?;
        Ok(AutomaticProtection {
            ctx: self.ctx.without_cancel(),
            _gate: gate,
            _hold: None,
            _sweep: PhantomData,
        })
    }
}

impl Drop for SweepLease {
    fn drop(&mut self) {
        self.cancel.cancel();
        let idle = {
            let mut state = self.of.state.lock();
            if state.sweep.as_ref().is_none_or(|sweep| sweep.id != self.id) {
                return;
            }
            state.sweep = None;
            state.take_when_idle()
        };
        idle.into_iter().for_each(|run| run());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test]
    async fn protection_ends_a_sweep_and_keeps_removals_out() {
        let ctx = CancelCtx::background();
        let maintenance = Arc::new(WorktreeMaintenance::default());
        let sweep = maintenance.begin_sweep(&ctx).await;
        drop(sweep.try_automatic_removal().unwrap());
        let protected = maintenance.protect_from_automatic_cleanup(&ctx).await;
        let refused = sweep.try_automatic_removal().err().unwrap();
        assert!(refused.ended_by(CLEANUP_PREEMPTED));
        let alone = maintenance.try_automatic_removal(&ctx);
        assert!(alone.await.err().unwrap().ended_by(CLEANUP_PREEMPTED));
        drop((sweep, protected));
        let alone = maintenance.try_automatic_removal(&ctx);
        assert!(alone.await.is_ok());
    }

    #[tokio::test]
    async fn a_background_removal_that_was_refused_is_called_once_nothing_is_in_its_way() {
        let maintenance = Arc::new(WorktreeMaintenance::default());
        let ctx = CancelCtx::background();
        let called = Arc::new(AtomicUsize::new(0));
        let sweep = maintenance.begin_sweep(&ctx).await;
        let protected = maintenance.protect_from_automatic_cleanup(&ctx).await;
        let calls = called.clone();
        let when_idle = move || {
            calls.fetch_add(1, Ordering::Relaxed);
        };
        let refused = maintenance
            .try_background_removal(&ctx, when_idle, |_| async { Ok(()) })
            .await;
        assert!(refused.unwrap_err().ended_by(CLEANUP_PREEMPTED));
        drop(protected);
        assert_eq!(called.load(Ordering::Relaxed), 0, "the sweep still runs");
        drop(sweep);
        assert_eq!(called.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn a_background_removal_holds_up_whoever_asks_for_protection() {
        let maintenance = Arc::new(WorktreeMaintenance::default());
        let ctx = CancelCtx::background();
        maintenance
            .try_background_removal(
                &ctx,
                || {},
                |_protection| async {
                    let mut asks = std::pin::pin!(maintenance.protect_from_automatic_cleanup(&ctx));
                    assert!(futures_util::poll!(&mut asks).is_pending());
                    let mut sweeps = std::pin::pin!(maintenance.begin_sweep(&ctx));
                    assert!(futures_util::poll!(&mut sweeps).is_pending());
                    Ok(())
                },
            )
            .await
            .unwrap();
        drop(maintenance.protect_from_automatic_cleanup(&ctx).await);
    }
}
