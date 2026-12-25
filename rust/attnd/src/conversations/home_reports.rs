use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;

use crate::daemon::{Daemon, Nothing, STOPPING};
use attn_links::bridge::{self, RECONNECT_INTERVAL};
use attn_protocol::Command;
use attn_rt::receive::PartError;
use attn_rt::{BoxFuture, CancelCtx, clock};
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;

const RETRY_TIMER: &str = "claude-mod-report-retry";

/// What an outpost tells its home, in the order it happened.
#[derive(Default)]
pub struct HomeReportQueue(Mutex<Queue>);

#[derive(Default)]
struct Queue {
    waiting: VecDeque<HomeReport>,
    sending: bool,
}

struct HomeReport {
    name: &'static str,
    send: Box<dyn FnOnce(Arc<Daemon>, CancelCtx) -> BoxFuture<Result<(), Unanswered>> + Send>,
    done: Option<Told>,
}

/// Runs once the home has answered.
pub type Told = Box<dyn FnOnce() + Send>;

/// Why a call to the home has no answer.
#[derive(Debug)]
pub enum Unanswered {
    Stopping,
    Refused(PartError),
}

impl fmt::Display for Unanswered {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unanswered::Stopping => to.write_str(STOPPING),
            Unanswered::Refused(err) => err.fmt(to),
        }
    }
}

impl Daemon {
    pub fn enqueue_home_report<M>(self: &Arc<Self>, report: M, done: Option<Told>)
    where
        M: Command + Serialize + Clone + Send + Sync + 'static,
    {
        let report = HomeReport {
            name: M::CMD,
            send: Box::new(|d, ctx| {
                Box::pin(async move { d.call_home::<M, Nothing>(&ctx, report).await.map(drop) })
            }),
            done,
        };
        let mut queue = self.conversations.reports.0.lock();
        queue.waiting.push_back(report);
        if !queue.sending {
            let (ctx, held) = self.clock.hold_under(self.life.ctx());
            let d = self.clone();
            queue.sending = self.life.go("homeReports", async move {
                let _held = held;
                d.send_home_reports(&ctx).await;
            });
        }
    }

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

    /// Asks the home until it answers.
    pub async fn call_home<M, R>(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        message: M,
    ) -> Result<R, Unanswered>
    where
        M: Command + Serialize + Clone + Send + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        let mut unreachable = false;
        loop {
            let err = match self.call::<M, R>(ctx, message.clone()).await {
                Ok(answer) => return Ok(answer),
                Err(err) if self.home_answered(&err) => return Err(Unanswered::Refused(err)),
                Err(err) => err,
            };
            if !unreachable {
                let every = RECONNECT_INTERVAL.as_secs();
                self.logf(&format!(
                    "{} waits for the home, trying every {every}s: {err}",
                    M::CMD
                ));
            }
            unreachable = true;
            let mut retry = self.clock.new_timer(RETRY_TIMER, RECONNECT_INTERVAL);
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return Err(Unanswered::Stopping),
                _ = retry.fired() => {}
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
