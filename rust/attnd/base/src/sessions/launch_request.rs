use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_foundation::launchmodel::LaunchModel;
use attn_protocol::{Session, SessionID, SpawnSessionMessage};
use attn_rt::golang::filepath;
use attn_store::{SessionLaunch, TerminalCommand};
use serde::{Deserialize, Serialize};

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
    #[serde(skip_serializing_if = "SessionID::is_empty")]
    pub opened_by_agent: SessionID,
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
    #[serde(skip_serializing_if = "LaunchModel::is_unknown")]
    pub recorded_model: LaunchModel,
}

/// Names a session whose folder its launch has yet to find after the repository, not by its id. The
/// store never holds this name, which would keep the session from getting a title.
pub fn name_after_repository(session: &mut Session, launch: Option<&SessionLaunch>) {
    if session.label != session.id.as_str() {
        return;
    }
    let request = launch.and_then(|launch| serde_json::from_str(&launch.request).ok());
    let repository = request.and_then(|request: LaunchRequest| request.spawn.repository);
    if let Some(repository) = repository {
        session.label = filepath::base(&repository).into();
    }
}
