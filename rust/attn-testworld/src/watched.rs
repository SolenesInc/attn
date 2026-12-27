use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

/// Slowest healthy wait of the Go stack tests: 17 s at load 84 (seed s-ag2rpw, 2026-10-31).
pub const HANG_GUARD: Duration = Duration::from_secs(60);

/// State that other threads change and a test waits on.
#[derive(Default)]
pub struct Watched<T> {
    state: Mutex<T>,
    changed: Condvar,
}

impl<T> Watched<T> {
    pub fn change<R>(&self, act: impl FnOnce(&mut T) -> R) -> R {
        let done = act(&mut self.state.lock());
        self.changed.notify_all();
        done
    }

    pub fn wait<R>(
        &self,
        what: impl Fn(&T) -> String,
        mut check: impl FnMut(&mut T) -> Option<R>,
    ) -> R {
        let deadline = Instant::now() + HANG_GUARD;
        let mut state = self.state.lock();
        loop {
            if let Some(found) = check(&mut state) {
                return found;
            }
            if self.changed.wait_until(&mut state, deadline).timed_out() {
                panic!("still awaiting {} after {HANG_GUARD:?}", what(&state));
            }
        }
    }
}
