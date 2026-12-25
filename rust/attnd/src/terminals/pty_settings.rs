//! What starts a terminal on this machine, and what the user can do when none can start.

use attn_harness::Error;
use attn_rt::CancelCtx;
use attn_terminals::ptybackend::{self, Kind, SpawnOptions};

use crate::daemon::Daemon;

impl Daemon {
    /// Gives the terminal a run of its own when it has none yet.
    pub async fn spawn_terminal(
        &self,
        ctx: &CancelCtx,
        mut options: SpawnOptions,
    ) -> Result<(), Error> {
        if options.lifecycle_id.is_empty() {
            options.lifecycle_id = uuid::Uuid::new_v4().to_string();
        }
        self.with_shared_host_remedy(self.backend.spawn(ctx, options).await)
    }

    pub async fn require_launchable_host(&self, ctx: &CancelCtx) -> Result<(), Error> {
        self.with_shared_host_remedy(self.backend.require_launchable_host(ctx).await)
    }

    fn with_shared_host_remedy(&self, done: Result<(), ptybackend::Error>) -> Result<(), Error> {
        done.map_err(|err| match err.is(Kind::HostUnavailable) {
            true => format!("{err}. {}", self.shared_host_remedy()).into(),
            false => err.into(),
        })
    }

    pub fn shared_host_remedy(&self) -> &'static str {
        match self.enrollment_status().is_outpost() {
            true => "Update this outpost from its home, which installs attn-pty-host.",
            false => "Reinstall attn to restore attn-pty-host.",
        }
    }
}
