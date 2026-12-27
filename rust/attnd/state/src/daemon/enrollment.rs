use attn_network::enrollment::Status;

use crate::daemon::Daemon;

impl Daemon {
    pub fn enrollment_status(&self) -> Status {
        self.enrollment.lock().clone()
    }
}
