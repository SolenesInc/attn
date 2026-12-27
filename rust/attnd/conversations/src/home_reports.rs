use std::sync::Arc;

use attn_links::bridge;
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, clock};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::conversations::home_reports::{HomeReport, Unanswered};
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    async fn send_home_reports(self: &Arc<Self>, ctx: &CancelCtx) {
        let _let_go = (!self.enrollment_status().is_home()).then(|| clock::let_go(ctx));
        loop {
            let next = {
                let mut queue = self.conversations.reports.0.lock();
                let next = queue.waiting.pop_front();
                queue.sending = next.is_some();
                next
            };
            let Some(HomeReport { name, send, done }) = next else {
                return;
            };
            match send(self.clone(), ctx.clone()).await {
                Err(Unanswered::Stopping) => return,
                Err(err) => self.logf(&format!(
                    "home report: the home refused {name}; dropped it: {err}"
                )),
                Ok(()) => {}
            }
            if let Some(done) = done {
                done();
            }
        }
    }

    fn home_answered(&self, err: &PartError) -> bool {
        self.enrollment_status().is_home() || bridge_answered(err)
    }
}

pub fn bridge_answered(err: &PartError) -> bool {
    let rejected = err.downcast_ref::<bridge::Error>();
    let rejected = rejected.and_then(bridge::Error::call_rejected);
    rejected.is_some_and(|rejected| !rejected.transient())
}
