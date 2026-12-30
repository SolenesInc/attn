#![expect(
    clippy::disallowed_types,
    reason = "Lifetime owns the underlying task tracker and spawn calls"
)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tokio_util::task::task_tracker::TaskTrackerToken;

use crate::cancel::CancelCtx;
use crate::clock::Clock;
use crate::db::Database;

// Go's receipt for the same wait: stops took 3.2s at most and 102ms at p99 over 18,500 restart wire-test stops.
const STRAGGLER_REPORT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Lifetime(Arc<Inner>);

struct Inner {
    runtime: Handle,
    ctx: CancelCtx,
    tracker: TaskTracker,
    admission: Mutex<Admission>,
    database: Option<Arc<Database>>,
}

#[derive(Default)]
struct Admission {
    ended: bool,
    running: BTreeMap<String, usize>,
}

#[must_use = "keep the hold until the work ends so a stop waits for it"]
pub struct Held {
    inner: Arc<Inner>,
    name: String,
    _tracked: TaskTrackerToken,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut admission = self.inner.admission.lock();
        if let Some(count) = admission.running.get_mut(&self.name) {
            *count -= 1;
            if *count == 0 {
                admission.running.remove(&self.name);
            }
        }
    }
}

impl Lifetime {
    /// Call it on a runtime thread. Every other method works on any thread, such as the database's.
    #[expect(
        clippy::new_without_default,
        reason = "constructor requires explicit runtime context"
    )]
    pub fn new() -> Lifetime {
        Lifetime::beside(None)
    }

    /// Its work runs `near` the database.
    pub fn near(database: Arc<Database>) -> Lifetime {
        Lifetime::beside(Some(database))
    }

    fn beside(database: Option<Arc<Database>>) -> Lifetime {
        Lifetime(Arc::new(Inner {
            runtime: Handle::current(),
            ctx: CancelCtx::default(),
            tracker: TaskTracker::new(),
            admission: Mutex::default(),
            database,
        }))
    }

    pub fn ctx(&self) -> &CancelCtx {
        &self.0.ctx
    }

    pub fn done(&self) -> &CancellationToken {
        self.0.ctx.token()
    }

    pub fn ended(&self) -> bool {
        self.0.admission.lock().ended
    }

    #[must_use = "start work only with a hold and keep it until the work ends"]
    pub fn hold(&self, name: &str) -> Option<Held> {
        let mut admission = self.0.admission.lock();
        if admission.ended {
            return None;
        }
        *admission.running.entry(name.to_string()).or_insert(0) += 1;
        Some(Held {
            inner: self.0.clone(),
            name: name.to_string(),
            _tracked: self.0.tracker.token(),
        })
    }

    pub async fn run<T>(&self, name: &str, work: impl Future<Output = T>) -> Option<T> {
        let _held = self.hold(name)?;
        Some(work.await)
    }

    /// False when the lifetime has ended, and the work is dropped.
    pub fn go(&self, name: &str, work: impl Future<Output = ()> + Send + 'static) -> bool {
        self.go_or_hand_back(name, work).is_ok()
    }

    /// Go's `if !life.Go(name, fn) { fn() }`: a refused future comes back unstarted, for the caller to await in place.
    #[expect(
        clippy::disallowed_methods,
        reason = "Lifetime owns the underlying task tracker and spawn calls"
    )]
    pub fn go_or_hand_back<F: Future<Output = ()> + Send + 'static>(
        &self,
        name: &str,
        work: F,
    ) -> Result<(), F> {
        let Some(held) = self.hold(name) else {
            return Err(work);
        };
        match self.0.database.clone() {
            Some(database) => self.0.runtime.spawn(async move {
                database.near(work).await;
                drop(held);
            }),
            None => self.0.runtime.spawn(async move {
                work.await;
                drop(held);
            }),
        };
        Ok(())
    }

    /// Go's life.AfterFunc: nothing runs once the lifetime has ended, and a stop waits for work that has started.
    pub fn after_func(
        &self,
        clock: &Clock,
        name: &str,
        delay: Duration,
        work: impl FnOnce() -> crate::BoxFuture<()> + Send + 'static,
    ) -> crate::clock::FuncTimer {
        clock.after_func(self, name, delay, work)
    }

    /// `after_func` at an instant of `Clock::wall`.
    pub fn after_func_at(
        &self,
        clock: &Clock,
        name: &str,
        at: SystemTime,
        work: impl FnOnce() -> crate::BoxFuture<()> + Send + 'static,
    ) -> crate::clock::FuncTimer {
        clock.after_func_at(self, name, at, work)
    }

    /// Cancels after it lets go of the admission lock, so whatever the cancellation wakes or calls can ask the lifetime.
    pub fn end(&self) {
        self.0.admission.lock().ended = true;
        self.0.tracker.close();
        self.0.ctx.cancel();
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it reports tasks that hold up a stop, also under a clock that stands still"
    )]
    pub async fn wait(&self, logf: impl Fn(&str)) {
        let drained = self.0.tracker.wait();
        tokio::pin!(drained);
        tokio::select! {
            () = &mut drained => return,
            () = tokio::time::sleep(STRAGGLER_REPORT) => {
                logf(&format!("daemon stop still waiting after {} on: {}", crate::golang::duration_string(STRAGGLER_REPORT), self.stragglers()));
            }
        }
        drained.await;
    }

    pub fn stragglers(&self) -> String {
        let admission = self.0.admission.lock();
        admission
            .running
            .iter()
            .map(|(name, count)| format!("{name} x{count}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}
