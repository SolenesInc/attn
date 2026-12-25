use std::path::Path;

use attn_foundation::buildinfo;
use attn_foundation::setting::{self, Setting};
use attn_rt::bus::Logf;
use attn_rt::files::Fs;

use crate::daemon::Daemon;

impl Daemon {
    /// Looks for a newer release again and again. Nothing looks for one yet.
    pub async fn run_release_check_loop(&self) {}
}

/// Ends or undoes a move of the home that the daemon stopped in the middle of, before anything opens the store. No move
/// starts here yet, so none is cut.
pub fn settle_home_move_at_start(_: &Fs, _: &Path, _: &str, _: &Logf) -> Result<(), String> {
    Ok(())
}

impl Daemon {
    /// Makes ready what the usage statistics need before they are on. Nothing is recorded yet, so they stay off.
    pub async fn start_analytics(&self) -> Result<(), String> {
        let key = &setting::ANALYTICS_ENABLED.key;
        Err(format!(
            "{key} is not converted: this daemon does not turn it on"
        ))
    }

    pub async fn configure_analytics(&self) {}

    /// What the settings say about this build and a newer one. Nothing looks for a newer one yet.
    pub fn update_settings(&self) -> [(&'static Setting, String); 7] {
        let build = buildinfo::get();
        [
            (&setting::UPDATE_INSTALL_KIND, "unknown".into()),
            (&setting::UPDATE_CURRENT_VERSION, build.version.clone()),
            (&setting::UPDATE_CURRENT_COMMIT, build.git_commit.clone()),
            (&setting::UPDATE_AVAILABLE_VERSION, String::new()),
            (&setting::UPDATE_AVAILABLE_URL, String::new()),
            (&setting::UPDATE_CHECKED_AT, String::new()),
            (&setting::UPDATE_CHECK_ERROR, String::new()),
        ]
    }
}

impl Daemon {
    /// Why no agent starts: the home is moving to another machine. No move starts here yet.
    pub fn move_holds_agents(&self) -> Option<&'static str> {
        None
    }
}
