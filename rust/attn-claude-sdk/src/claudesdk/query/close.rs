use super::Query;
use super::spawn_task;
use crate::claudesdk::*;

impl Query {
    /// Ends the query as the SDK's close() does: it ends stdin, sends SIGTERM if the CLI still runs CLOSE_GRACE later
    /// and SIGKILL KILL_AFTER after that, and returns once the query ended.
    pub async fn close(&self) {
        self.begin_close();
        self.inner.done.done().await;
    }

    /// close without the wait, as the SDK's close() returns at once. Until the CLI is gone, a call that needs the
    /// CLI's answer rejects with Error::Closed.
    pub fn begin_close(&self) {
        self.shutdown(Event::Close { at: self.now() });
    }

    pub(super) fn abort(&self) {
        self.inner.shared.lock().rest.aborted = true;
        self.shutdown(Event::Abort { at: self.now() });
    }

    pub(super) async fn abort_with_ctx(self) {
        tokio::select! {
            biased;
            _ = self.inner.done.done() => {}
            _ = self.inner.ctx.done() => self.abort(),
        }
    }

    /// Steps a close or an abort and starts the signal timers from it, whether stdin is still open, already ended, or
    /// blocked on a CLI that stopped reading.
    fn shutdown(&self, event: Event) {
        if self.inner.process.is_none() {
            return;
        }
        self.step(event);
        let mut shared = self.inner.shared.lock();
        for ask in shared.rest.asks.values() {
            ask.cancel();
        }
        if !shared.rest.ending {
            shared.rest.ending = true;
            spawn_task(&self.inner.life, "claude sdk stop", self.clone().finish());
        }
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a process")]
    pub(super) async fn finish(self) {
        let Some(process) = &self.inner.process else {
            return;
        };
        for (wait, signal) in [(CLOSE_GRACE, libc::SIGTERM), (KILL_AFTER, libc::SIGKILL)] {
            tokio::select! {
                biased;
                _ = self.inner.gone.done() => return,
                () = tokio::time::sleep(wait) => {}
            }
            if signal == libc::SIGTERM
                && self.inner.shared.lock().rest.aborted
                && let Some(end_signal) = &self.inner.end_signal
            {
                end_signal.cancel();
            }
            process.signal(signal);
        }
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a process")]
    pub(super) async fn stop_after_stdin_ends(self) {
        let Some(process) = &self.inner.process else {
            return;
        };
        process.stdin.closed().await;
        if let Some(end_signal) = &self.inner.end_signal {
            end_signal.cancel();
        }
        process.signal(libc::SIGTERM);
        tokio::select! {
            biased;
            _ = self.inner.gone.done() => {}
            () = tokio::time::sleep(KILL_AFTER) => process.signal(libc::SIGKILL),
        }
    }
}
