use crate::daemon::Daemon;

impl Daemon {
    /// Forgets the cached files when they came from another home. No file is cached yet.
    pub async fn file_cache_belongs_to(&self, _: &str) {}
}
