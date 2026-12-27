use std::sync::Arc;
use std::time::Duration;

use attn_machine::jobs::{BACKOFF_BASE, BACKOFF_CAP};

use crate::prelude::*;
use attnd_base::monitor::index::Applying;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::index::Binding;

const CATCH_UP_TIMER: &str = "monitorCatchUp";

#[methods]
impl Daemon {
    /// Asks the monitor for its view again, later each time, until the home applied its newest.
    pub(super) fn catch_up(
        self: &Arc<Self>,
        from: &Applying<'_>,
        binding: &Arc<Binding>,
        applied: u64,
        failure: Option<String>,
    ) {
        let Some(monitor) = &from.monitor else {
            return;
        };
        let session = &from.session;
        let revision = monitor.revision();
        if let Some(failure) = failure {
            self.logf(&format!(
                "monitor apply failed: session={session}: {failure}"
            ));
        }
        let index = &self.monitors.index;
        index.with_bound(session, binding, |bound| {
            if applied >= revision || self.life.ended() {
                bound.stop_catch_up();
                return;
            }
            if bound.catch_up.is_some() {
                return;
            }
            bound.retry_delay = match bound.retry_delay {
                Duration::ZERO => BACKOFF_BASE,
                delay => (delay * 2).min(BACKOFF_CAP),
            };
            let id = index.next_timer();
            let (d, session, binding) = (self.clone(), session.clone(), binding.clone());
            let monitor = monitor.clone();
            let delay = bound.retry_delay;
            let timer = self
                .life
                .after_func(&self.clock, CATCH_UP_TIMER, delay, move || {
                    Box::pin(async move {
                        let index = &d.monitors.index;
                        let due = index.with_bound(&session, &binding, |bound| {
                            bound.catch_up.take_if(|(timer, _)| *timer == id).is_some()
                        });
                        if due == Some(true) {
                            monitor.refresh().await;
                        }
                    })
                });
            bound.catch_up = Some((id, timer));
        });
    }
}
