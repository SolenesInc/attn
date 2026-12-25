//! What the store keeps of a launch, to go on with it after a restart or a failure.

use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_protocol::SpawnSessionMessage;
use attn_store::{SessionLaunch, TerminalCommand};
use serde::{Deserialize, Serialize};

use crate::daemon::Daemon;
use crate::repositories::launch_worktree::LaunchedWorktree;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchRequest {
    pub spawn: SpawnSessionMessage,
    pub policy: LaunchPolicy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<LaunchedWorktree>,
    /// The folder that the session's machine made of the one asked for.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub resolved_cwd: String,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchPolicy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<TerminalCommand>,
    #[serde(skip_serializing_if = "is_false")]
    pub install_workflow_skill: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub require_workflow_skill: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent_session_id: String,
    #[serde(skip_serializing_if = "UnattendedLaunchSpec::is_zero")]
    pub unattended_launch: UnattendedLaunchSpec,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub approval_route: String,
    #[serde(skip_serializing_if = "is_false")]
    pub preserve_approval_route: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub user_started: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub starts_launching: bool,
}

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
        launch.cwd = Some(spawn.cwd);
        launch.worktree = spawn.worktree;
        launch.repository = spawn.repository;
        launch.made_worktree = made.map(|made| made.path);
    }
    launch
}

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
