use std::time::Duration;

use attn_rt::clock::{FuncTimer, Hold};
use tokio::sync::{mpsc, oneshot};

use crate::registry::Host;
use crate::transcript::{TRANSCRIPT_POLL, TRANSCRIPT_POLL_INTERVAL};

/// Ends a pass when it is dropped.
enum Passed {
    First { _hold: Hold },
    Next { _done: oneshot::Sender<()> },
}

/// Wakes a watcher for its next pass. The timer's callback lasts until that pass is done, so a stepped clock waits for it.
pub(crate) struct TranscriptPoll<'a> {
    host: &'a dyn Host,
    timer: FuncTimer,
    due: mpsc::Sender<oneshot::Sender<()>>,
    passes: mpsc::Receiver<oneshot::Sender<()>>,
    passed: Option<Passed>,
}

impl<'a> TranscriptPoll<'a> {
    pub fn start(host: &'a dyn Host, first: Hold) -> TranscriptPoll<'a> {
        let (due, passes) = mpsc::channel(1);
        TranscriptPoll {
            host,
            timer: arm(host, due.clone()),
            due,
            passes,
            passed: Some(Passed::First { _hold: first }),
        }
    }

    pub fn finish_pass(&mut self) {
        self.passed = None;
    }

    /// Cancel safe: a pass is taken only by the call that returns.
    pub async fn next(&mut self) {
        let Some(done) = self.passes.recv().await else {
            return;
        };
        self.passed = Some(Passed::Next { _done: done });
        self.timer = arm(self.host, self.due.clone());
    }
}

fn arm(host: &dyn Host, due: mpsc::Sender<oneshot::Sender<()>>) -> FuncTimer {
    let clock = host.clock();
    let next_beat = TRANSCRIPT_POLL_INTERVAL - since_beat(clock.monotonic());
    host.life()
        .after_func(clock, TRANSCRIPT_POLL, next_beat, move || {
            Box::pin(async move {
                let (done, passed) = oneshot::channel();
                if due.send(done).await.is_ok() {
                    drop(due);
                    let _ = passed.await;
                }
            })
        })
}

/// All watchers poll on one beat, so that many idle sessions wake the machine no more often than one.
fn since_beat(now: Duration) -> Duration {
    Duration::from_nanos((now.as_nanos() % TRANSCRIPT_POLL_INTERVAL.as_nanos()) as u64)
}
