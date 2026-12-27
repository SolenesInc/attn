use crate::daemon::Daemon;

impl Daemon {
    pub fn is_outpost(&self) -> bool {
        self.enrollment_status().is_outpost()
    }
}
