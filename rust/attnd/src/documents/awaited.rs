use crate::daemon::Daemon;

impl Daemon {
    /// The state of the copies between machines, and its error. Nothing copies yet.
    pub fn notebook_sync_settings(&self) -> (String, String) {
        ("off".into(), String::new())
    }

    /// Where a file of an outpost's copy of the Notebook is in the home's. No outpost has a copy yet.
    pub fn notebook_path_at_home(
        &self,
        _profile: &str,
        _host: &str,
        _path: &str,
    ) -> Option<String> {
        None
    }

    /// Where a file of the home's Notebook is in an outpost's copy. No outpost has a copy yet.
    pub fn notebook_path_on(&self, _profile: &str, _host: &str, _path: &str) -> Option<String> {
        None
    }
}
