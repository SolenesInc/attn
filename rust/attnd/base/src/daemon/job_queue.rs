use attn_machine::jobs::Runner;

use attnd_macros::methods;
use attnd_state::daemon::job_queue::JobQueue;

#[methods]
impl JobQueue {
    /// None before the start and while the home is held since the start.
    pub fn runner(&self) -> Option<Runner> {
        self.runner.lock().clone()
    }
}
