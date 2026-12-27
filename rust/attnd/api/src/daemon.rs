pub mod bus;
pub mod features;
pub mod held_work;
pub mod home_role;
pub mod profile_action;
pub mod projections;
pub mod route;
pub mod websocket;

use std::time::Duration;

use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Runs `tick` each time the interval has passed since the one before it ended, until the daemon stops.
    pub async fn every<F: Future<Output = ()> + Send>(
        &self,
        timer: &str,
        interval: Duration,
        tick: impl Fn() -> F + Send,
    ) {
        let mut timer = self.clock.new_timer(timer, interval);
        loop {
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                _ = timer.fired() => {}
            }
            tick().await;
            timer.reset(interval);
        }
    }
}
