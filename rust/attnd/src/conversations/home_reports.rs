//! What happens on a machine that its home keeps, told in the order in which it happened.

use std::collections::VecDeque;
use std::sync::Arc;

use attn_harness::Error;
use attn_links::bridge::RECONNECT_INTERVAL;
use attn_protocol::Command;
use attn_rt::CancelCtx;
use attn_rt::clock::let_go;
use attn_rt::golang::duration_string;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;

use crate::daemon::Daemon;

const CLAUDE_MOD_REPORT_RETRY_TIMER: &str = "claude-mod-report-retry";

#[derive(Default)]
pub struct HomeReports(Mutex<Queue>);

#[derive(Default)]
struct Queue {
    queued: VecDeque<HomeReport>,
    sending: bool,
}

struct HomeReport {
    cmd: &'static str,
    fields: Value,
    done: Done,
}

type Done = Box<dyn FnOnce() + Send>;

/// Why a report did not reach the home for good.
enum Untold {
    DaemonStopping,
    Refused(Error),
}

impl HomeReports {
    /// True when nobody sends yet, so that the caller has to.
    fn put(&self, report: HomeReport) -> bool {
        let mut queue = self.0.lock();
        queue.queued.push_back(report);
        !std::mem::replace(&mut queue.sending, true)
    }

    fn next(&self) -> Option<HomeReport> {
        let mut queue = self.0.lock();
        let next = queue.queued.pop_front();
        queue.sending = next.is_some();
        next
    }
}

impl Daemon {
    /// Tells the home what happened here, after the reports before it.
    pub fn enqueue_home_report<M: Command + Serialize>(self: &Arc<Self>, report: M) {
        self.enqueue_home_report_then(report, || {});
    }

    /// The same, and calls `done` once the home has taken the report or refused it.
    pub fn enqueue_home_report_then<M: Command + Serialize>(
        self: &Arc<Self>,
        report: M,
        done: impl FnOnce() + Send + 'static,
    ) {
        let fields = match serde_json::to_value(&report) {
            Ok(fields) => fields,
            Err(err) => return self.logf(&format!("home report {}: {err}", M::CMD)),
        };
        let first = self.conversations.home_reports.put(HomeReport {
            cmd: M::CMD,
            fields,
            done: Box::new(done),
        });
        if !first {
            return;
        }
        let (ctx, held) = self.clock.hold_under(self.life.ctx());
        let d = self.clone();
        self.life.go("homeReports", async move {
            d.send_home_reports(&ctx).await;
            drop(held);
        });
    }

    async fn send_home_reports(self: &Arc<Self>, ctx: &CancelCtx) {
        let away = !self.enrollment_status().is_home();
        let _waiting = away.then(|| let_go(ctx));
        while let Some(report) = self.conversations.home_reports.next() {
            match self.tell_home(ctx, report.cmd, &report.fields).await {
                Ok(()) => {}
                Err(Untold::DaemonStopping) => return,
                Err(Untold::Refused(err)) => self.logf(&format!(
                    "home report: the home refused {}; dropped it: {err}",
                    report.cmd
                )),
            }
            (report.done)();
        }
    }

    async fn tell_home(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        cmd: &'static str,
        fields: &Value,
    ) -> Result<(), Untold> {
        let mut unreachable = false;
        loop {
            let Err(err) = self.tell(ctx, cmd, fields).await else {
                return Ok(());
            };
            if self.enrollment_status().is_home() || self.bridge_answered(&err) {
                return Err(Untold::Refused(err));
            }
            if !unreachable {
                self.logf(&format!(
                    "{cmd} waits for the home, trying every {}: {err}",
                    duration_string(RECONNECT_INTERVAL)
                ));
            }
            unreachable = true;
            let mut retry = self
                .clock
                .new_timer(CLAUDE_MOD_REPORT_RETRY_TIMER, RECONNECT_INTERVAL);
            tokio::select! {
                _ = retry.fired() => {}
                () = self.life.done().cancelled() => return Err(Untold::DaemonStopping),
            }
        }
    }
}
