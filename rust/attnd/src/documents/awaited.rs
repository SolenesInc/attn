use crate::daemon::Daemon;

impl Daemon {
    /// The state of the copies between machines, and its error. Nothing copies yet.
    pub fn notebook_sync_settings(&self) -> (String, String) {
        ("off".into(), String::new())
    }
}
