use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Starts work that the daemon begins on its own, and holds the step clock until the work ends, so that a test that settles
    /// the daemon waits for it. The work lets go with `clock::let_go` while it waits for something outside the daemon.
    #[track_caller]
    pub fn go_held<F: Future<Output = ()> + Send + 'static>(
        &self,
        name: &str,
        work: impl FnOnce(CancelCtx) -> F,
    ) {
        let (ctx, held) = self.clock.hold_under(&CancelCtx::background());
        let work = work(ctx);
        self.life.go(name, async move {
            work.await;
            drop(held);
        });
    }

    /// As `go_held`, for work that runs only while this daemon is the active home, and under its context.
    #[track_caller]
    pub fn spawn_held<F: Future<Output = ()> + Send + 'static>(
        &self,
        name: &str,
        work: impl FnOnce(CancelCtx) -> F,
    ) {
        let held = self.clock.hold();
        self.spawn_at_home(name, |home| {
            let work = work(home);
            async move {
                work.await;
                drop(held);
            }
        });
    }
}
