//! What the store keeps of a launch, to go on with it after a restart or a failure.

use attn_store::SessionLaunch;

use attnd_base::sessions::launch_request::LaunchRequest;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub fn wire_launch(stored: SessionLaunch) -> attn_protocol::SessionLaunch {
    let mut launch = attn_protocol::SessionLaunch {
        steps: stored.steps,
        ..Default::default()
    };
    if let Ok(LaunchRequest {
        spawn, worktree, ..
    }) = serde_json::from_str(&stored.request)
    {
        let here = spawn.host.as_deref().unwrap_or_default().is_empty();
        let made = worktree.filter(|made| here && !made.path.is_empty() && !made.shared);
        launch.cwd = Some(spawn.cwd.into());
        launch.worktree = spawn.worktree;
        launch.repository = spawn.repository;
        launch.made_worktree = made.map(|made| made.path);
    }
    launch
}

#[methods]
impl Daemon {
    pub async fn stored_launch_request(
        &self,
        id: &str,
    ) -> Result<(SessionLaunch, LaunchRequest), String> {
        let stored = self.store.session_launch(id).await;
        let stored = stored.ok_or_else(|| format!("session {id} has no launch"))?;
        let request = serde_json::from_str(&stored.request)
            .map_err(|err| format!("decode the launch of session {id}: {err}"))?;
        Ok((stored, request))
    }
}
