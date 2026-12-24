use std::collections::HashMap;

use attn_rt::{CancelCtx, CancelGuard, KeyedGuard, KeyedLocks, pausepoint};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::pausepoints;

#[derive(Default)]
struct Entry {
    close_waiting: usize,
    launch: Option<(Option<CancelGuard>, CancellationToken)>,
    tearing_down: Option<CancellationToken>,
}

impl Entry {
    fn idle(&self) -> bool {
        self.close_waiting == 0 && self.launch.is_none() && self.tearing_down.is_none()
    }
}

/// Go keeps seven phases. The slice reaches launching, live and closing, and the store holds closed.
#[derive(Default)]
pub struct SessionLifecycles {
    gates: KeyedLocks<String>,
    entries: Mutex<HashMap<String, Entry>>,
}

pub struct LaunchRun<'a> {
    lifecycles: &'a SessionLifecycles,
    id: String,
    pub ctx: CancelCtx,
}

impl Drop for LaunchRun<'_> {
    fn drop(&mut self) {
        self.lifecycles.settle(&self.id, |entry| {
            if let Some((_, done)) = entry.launch.take() {
                done.cancel();
            }
        });
    }
}

pub struct Teardown {
    lifecycles: std::sync::Arc<SessionLifecycles>,
    id: String,
}

impl Drop for Teardown {
    fn drop(&mut self) {
        self.lifecycles.settle(&self.id, |entry| {
            if let Some(done) = entry.tearing_down.take() {
                done.cancel();
            }
        });
    }
}

impl SessionLifecycles {
    fn settle(&self, id: &str, change: impl FnOnce(&mut Entry)) {
        let mut entries = self.entries.lock();
        if let Some(entry) = entries.get_mut(id) {
            change(entry);
            if entry.idle() {
                entries.remove(id);
            }
        }
    }

    pub async fn lock(&self, id: &str) -> KeyedGuard<String> {
        self.gates.lock(id.to_string()).await
    }

    pub fn closing(&self, id: &str) -> bool {
        self.entries
            .lock()
            .get(id)
            .is_some_and(|entry| entry.close_waiting > 0 || entry.tearing_down.is_some())
    }

    pub fn launching(&self, id: &str) -> bool {
        self.entries
            .lock()
            .get(id)
            .is_some_and(|entry| entry.launch.is_some())
    }

    pub fn begin_launch(&self, parent: &CancelCtx, id: &str) -> Result<LaunchRun<'_>, String> {
        let mut entries = self.entries.lock();
        let entry = entries.entry(id.to_string()).or_default();
        if entry.close_waiting > 0 || entry.tearing_down.is_some() {
            return Err(format!("session {id} is closing"));
        }
        if entry.launch.is_some() {
            return Err(format!("session {id} is launching"));
        }
        let (ctx, cancel) = parent.with_cancel();
        entry.launch = Some((Some(cancel), CancellationToken::new()));
        Ok(LaunchRun {
            lifecycles: self,
            id: id.into(),
            ctx,
        })
    }

    /// Cancels a launch that still runs, waits for it to end, then takes the session's gate.
    pub async fn acquire_close(&self, id: &str) -> KeyedGuard<String> {
        let launching = {
            let mut entries = self.entries.lock();
            let entry = entries.entry(id.to_string()).or_default();
            entry.close_waiting += 1;
            entry.launch.as_mut().map(|(cancel, done)| {
                cancel.take();
                done.clone()
            })
        };
        let _waiting = CloseWaiting {
            lifecycles: self,
            id,
        };
        if let Some(done) = launching {
            pausepoint::at(pausepoints::LAUNCH_CLOSE_WAITING).await;
            done.cancelled().await;
        }
        self.lock(id).await
    }

    pub fn begin_closing(self: &std::sync::Arc<Self>, id: &str) -> Option<Teardown> {
        let mut entries = self.entries.lock();
        let entry = entries.entry(id.to_string()).or_default();
        if entry.tearing_down.is_some() {
            return None;
        }
        entry.tearing_down = Some(CancellationToken::new());
        Some(Teardown {
            lifecycles: self.clone(),
            id: id.into(),
        })
    }
}

struct CloseWaiting<'a> {
    lifecycles: &'a SessionLifecycles,
    id: &'a str,
}

impl Drop for CloseWaiting<'_> {
    fn drop(&mut self) {
        self.lifecycles
            .settle(self.id, |entry| entry.close_waiting -= 1);
    }
}
