use std::path::Path;
use std::sync::Arc;

use attn_foundation::buildinfo;
use attn_foundation::setting::{self, Setting};
use attn_links::bridge::{self, MoveState};
use attn_links::outpostbuild::{Binaries, Source};
use attn_rt::CancelCtx;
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
    /// How far a move of this home is. None moves yet.
    pub fn bridge_move_state(&self) -> Option<MoveState> {
        None
    }

    /// The machine that a home moved to is connected again. No home moves yet.
    pub async fn home_returned(&self, _: &str) {}

    /// Watches whether the machine of a rolled back move is an outpost again. No move is rolled back yet.
    pub async fn follow_rolled_back_move(&self, _: &str, _: Option<&bridge::Error>) {}

    /// The programs of a build that another machine pushed here, fetched from that machine.
    pub async fn source_binaries(
        &self,
        _: &CancelCtx,
        _cache: &str,
        source: &Source,
        _platform: &str,
        _phase: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Binaries, Arc<dyn std::error::Error + Send + Sync>> {
        let machine = &source.machine_id;
        Err(Arc::new(bridge::Error::new(format!(
            "machine {machine} built this home; fetching a build from there is not converted"
        ))))
    }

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
