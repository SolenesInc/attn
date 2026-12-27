use attn_rt::CancelCtx;
use attn_store::Worktree;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Ends once the hosts of GitHub were looked for the first time.
    pub async fn github_hosts_looked_for(&self) {
        self.repositories.github.hosts_known.cancelled().await;
    }

    /// The worktree as git knows it, when attn has no record of it.
    pub async fn worktree_in_git(&self, ctx: &CancelCtx, path: &str) -> Option<Worktree> {
        self.read_worktree_from_git(ctx, path).await
    }
}
