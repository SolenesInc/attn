use std::path::Path;

use attn_links::bridge::{self, MoveState};
use attn_rt::bus::Logf;
use attn_rt::files::Fs;

use crate::daemon::Daemon;

/// Ends or undoes a move of the home that the daemon stopped in the middle of, before anything opens the store. No move
/// starts here yet, so none is cut.
pub fn settle_home_move_at_start(_: &Fs, _: &Path, _: &str, _: &Logf) -> Result<(), String> {
    Ok(())
}

impl Daemon {
    /// How far a move of this home is. None moves yet.
    pub fn bridge_move_state(&self) -> Option<MoveState> {
        None
    }

    /// The machine that a home moved to is connected again. No home moves yet.
    pub async fn home_returned(&self, _: &str) {}

    /// Watches whether the machine of a rolled back move is an outpost again. No move is rolled back yet.
    pub async fn follow_rolled_back_move(&self, _: &str, _: Option<&bridge::Error>) {}

    /// Why no agent starts: the home is moving to another machine. No move starts here yet.
    pub fn move_holds_agents(&self) -> Option<&'static str> {
        None
    }
}
