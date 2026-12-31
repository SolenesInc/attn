use attn_links::bridge::Identity;
use tokio::sync::watch;

/// Whether this machine is staging a build for its home while the home still runs its old build.
pub struct StagingHome(watch::Sender<bool>);

impl Default for StagingHome {
    fn default() -> Self {
        Self(watch::Sender::new(false))
    }
}

impl StagingHome {
    pub fn set(&self, staging: bool) {
        self.0.send_replace(staging);
    }

    pub fn watch(&self) -> watch::Receiver<bool> {
        self.0.subscribe()
    }
}

/// What the daemon keeps of updates while it runs.
#[derive(Default)]
pub struct Updates {
    /// Held while a run or a request begins or ends, so that one run at a time is open.
    pub runs: tokio::sync::Mutex<()>,
    /// Held while a release check updates offer notifications and records what it found.
    pub release_apply: tokio::sync::Mutex<()>,
    pub releases: parking_lot::Mutex<super::update_status::Availability>,
    pub notice: parking_lot::Mutex<super::update_outposts::Notice>,
    /// The run that was the latest when this daemon started.
    pub at_start: parking_lot::Mutex<Option<String>>,
    /// The home that did not take this machine's bridge because of its build.
    pub refused_by: parking_lot::Mutex<Option<Identity>>,
    /// Wakes who waits for the home to take this machine's bridge.
    pub bridged: tokio::sync::Notify,
    /// Wakes the same one when the home answers that its daemon still starts.
    pub home_starting: tokio::sync::Notify,
    pub staging_home: StagingHome,
}
