use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Runs the work while this daemon is the active home, whose context it gets. False when it is not.
    pub fn spawn_at_home<F: Future<Output = ()> + Send + 'static>(
        &self,
        name: &str,
        work: impl FnOnce(CancelCtx) -> F,
    ) -> bool {
        match self.role.context() {
            Some(home) => self.life.go(name, work(home)),
            None => false,
        }
    }
}
