use std::path::Path;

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
