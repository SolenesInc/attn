use crate::daemon::Daemon;

impl Daemon {
    /// The profiles that watch a pull request. Nothing watches one yet.
    pub async fn pull_request_watch_profiles(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}
