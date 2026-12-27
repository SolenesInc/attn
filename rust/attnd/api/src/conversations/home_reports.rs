use std::sync::Arc;

use attn_links::bridge::RECONNECT_INTERVAL;
use attn_protocol::Command;
use attn_rt::CancelCtx;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::prelude::*;
use attnd_base::conversations::home_reports::RETRY_TIMER;
use attnd_base::daemon::route::Nothing;
use attnd_macros::methods;
use attnd_state::conversations::home_reports::{HomeReport, Told, Unanswered};
use attnd_state::daemon::Daemon;

#[methods]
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
}
