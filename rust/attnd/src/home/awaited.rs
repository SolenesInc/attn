use std::path::Path;
use std::time::SystemTime;

use attn_harness::Error;
use attn_machine::analytics::Stream;
use attn_rt::bus::Logf;
use attn_rt::files::Fs;
use serde::Serialize;

use crate::daemon::Daemon;

/// Ends or undoes a move of the home that the daemon stopped in the middle of, before anything opens the store. No move
/// starts here yet, so none is cut.
pub fn settle_home_move_at_start(_: &Fs, _: &Path, _: &str, _: &Logf) -> Result<(), String> {
    Ok(())
}

/// Analytics, which nothing writes yet.
impl Daemon {
    pub async fn analytics_captured_since(&self, _: SystemTime) -> bool {
        false
    }

    pub async fn append_analytics_at(
        &self,
        _: Stream,
        _: &str,
        _: &str,
        _: SystemTime,
        _: &(impl Serialize + Sync),
    ) -> Result<(), Error> {
        Ok(())
    }
}
