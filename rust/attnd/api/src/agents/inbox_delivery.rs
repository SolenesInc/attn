use std::sync::atomic::Ordering;
use std::time::Duration;

use attn_rt::BoxFuture;

use attnd_macros::methods;
use attnd_state::agents::inbox_delivery::Armed;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Runs the work after a while, unless the state got another timer or none meanwhile.
    fn arm(
        &self,
        name: &str,
        delay: Duration,
        work: impl FnOnce(u64) -> BoxFuture<()> + Send + 'static,
    ) -> Armed {
        let id = self.agents.inbox.timers.fetch_add(1, Ordering::Relaxed);
        let run = move || work(id);
        Armed {
            id,
            _timer: self.life.after_func(&self.clock, name, delay, run),
        }
    }
}
