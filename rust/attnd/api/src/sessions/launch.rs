use std::sync::Arc;

use attn_protocol::Session;
use attn_rt::{BoxFuture, golang};

use crate::repositories::launch_worktree::LaunchRecord;
use attnd_base::repositories::launch_worktree::LaunchedWorktree;
use attnd_base::sessions::launch::git_error;
use attnd_base::sessions::launch_request::LaunchRequest;
use attnd_state::daemon::Daemon;

/// Keeps what the worktree of a launch comes to.
pub struct Recorded {
    pub d: Arc<Daemon>,
    /// None for a launch that the store does not have.
    pub session: Option<Session>,
    pub label: String,
    pub stored: LaunchRequest,
}

impl LaunchRecord for Recorded {
    fn moved(&self, cwd: String) -> BoxFuture<attn_git::Result<()>> {
        let (d, label) = (self.d.clone(), self.label.clone());
        let session = self.session.clone();
        Box::pin(async move {
            let Some(session) = session else {
                return Ok(());
            };
            let id = session.id.clone();
            let session = Session {
                directory: cwd.into(),
                ..session
            };
            let moved = d.store.add_checked_unless_teardown(session, &label).await;
            let moved = moved.map(drop);
            moved.map_err(|err| git_error(&format!("move session {id} into its worktree: {err}")))
        })
    }

    fn progressed(&self, worktree: LaunchedWorktree) -> BoxFuture<attn_git::Result<()>> {
        let (d, id) = (self.d.clone(), self.stored.spawn.id.clone());
        let stored = LaunchRequest {
            worktree: Some(worktree),
            ..self.stored.clone()
        };
        let recorded = self.session.is_some();
        Box::pin(async move {
            if !recorded {
                return Ok(());
            }
            let request = golang::json(&stored).map_err(|err| git_error(&err))?;
            let stored = d.store.set_launch_request(id.as_str(), &request).await;
            stored.map_err(|err| git_error(&err))
        })
    }
}
