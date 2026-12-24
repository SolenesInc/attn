use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use attn_rt::clock::FuncTimer;

use crate::registry::Monitor;

pub const REVIEWER_DWELL_TIMER: &str = "reviewer-dwell";

pub(crate) struct DwellPending {
    state: &'static str,
    ended: Arc<AtomicBool>,
    _ends: FuncTimer,
}

impl Monitor {
    /// Whether a resolution to the state has stood for as long as it must.
    pub(crate) fn dwell_ready(self: &Arc<Self>, state: &'static str, dwell: Duration) -> bool {
        let mut locked = self.lock();
        let pending = locked.dwell.take_if(|_| dwell.is_zero());
        if pending.is_some() || dwell.is_zero() {
            return true;
        }
        if let Some(pending) = locked
            .dwell
            .as_ref()
            .filter(|pending| pending.state == state)
        {
            let ended = pending.ended.load(Ordering::Acquire);
            if ended {
                locked.dwell = None;
            }
            return ended;
        }
        let ended = Arc::new(AtomicBool::new(false));
        let (monitor, over) = (self.clone(), ended.clone());
        let host = locked.host();
        let life = host.life();
        let ends = life.after_func(host.clock(), REVIEWER_DWELL_TIMER, dwell, move || {
            Box::pin(async move {
                over.store(true, Ordering::Release);
                monitor.resolve_soon();
            })
        });
        locked.dwell = Some(DwellPending {
            state,
            ended,
            _ends: ends,
        });
        false
    }
}
