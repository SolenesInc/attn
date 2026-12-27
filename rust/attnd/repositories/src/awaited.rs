use std::io::ErrorKind;

use attn_rt::golang::text::PathError;
use attn_rt::{CancelCtx, files};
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

    /// The folder that a program starts in, once it is known to be there.
    pub async fn ready_directory(&self, cwd: &str) -> Result<String, String> {
        let cwd = cwd.trim().to_string();
        if cwd.is_empty() {
            return Err("launch names no directory to start in".into());
        }
        files::run(move |fs| match fs.metadata(&cwd) {
            Err(err) if err.kind() == ErrorKind::NotFound => Err(format!(
                "launch directory {cwd} is unavailable; the worktree sweep may have removed it before launch"
            )),
            Err(err) => Err(format!(
                "launch directory {cwd}: {}",
                PathError::new("stat", &cwd, err)
            )),
            Ok(info) if !info.is_dir() => {
                Err(format!("launch directory is not a directory: {cwd}"))
            }
            Ok(_) => Ok(cwd),
        })
        .await
    }
}
