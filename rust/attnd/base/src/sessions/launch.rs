use attn_git::checkout::Admission;
use attn_protocol::{LaunchStep, Session, SessionKind, SpawnSessionMessage};

use crate::repositories::launch_worktree::WorktreeStep;
use crate::sessions::launch_request::{LaunchPolicy, LaunchRequest};
use crate::sessions::spawn_pipeline::SpawnPolicy;

/// One step of a launch, as it is shown, and what it does.
pub struct Step {
    pub step: LaunchStep,
    pub run: StepRun,
}

#[derive(Clone)]
pub enum StepRun {
    Machine,
    Harness,
    Notebook,
    Repository,
    Worktree(WorktreeStep),
    /// Starts the terminal or the chat. Only the last step.
    Start,
}

impl LaunchRequest {
    pub fn resumed(self) -> (SpawnSessionMessage, SpawnPolicy) {
        let LaunchPolicy {
            command,
            install_workflow_skill,
            require_workflow_skill,
            parent_session_id,
            opened_by_agent,
            unattended_launch,
            approval_route,
            preserve_approval_route,
            user_started,
            starts_launching,
            recorded_model,
        } = self.policy;
        let policy = SpawnPolicy {
            command,
            install_workflow_skill,
            require_workflow_skill,
            parent_session_id,
            opened_by_agent,
            unattended_launch,
            approval_route,
            preserve_approval_route,
            user_started,
            starts_launching,
            recorded_model,
            resumes_launch: true,
            ..SpawnPolicy::default()
        };
        let spawn = SpawnSessionMessage {
            placement: None,
            ..self.spawn
        };
        (spawn, policy)
    }
}

pub fn git_error(err: &impl ToString) -> attn_git::Error {
    attn_git::Error::new(err.to_string())
}

/// The start that repeats the session's last one, as its launch intent keeps it.
pub fn stored_intent_spawn(
    session: &Session,
    intent: attn_store::LaunchIntent,
    start: Admission,
    cols: i64,
    rows: i64,
) -> (SpawnSessionMessage, SpawnPolicy) {
    let given = |text: String| (!text.is_empty()).then_some(text);
    let model = intent.launched_model();
    let mut msg = SpawnSessionMessage {
        id: session.id.clone(),
        host: session.host.clone(),
        cwd: session.directory.as_unverified_str().to_string(),
        agent: session.agent.clone(),
        kind: Some(session.kind.clone()),
        profile_id: session.profile_id.clone(),
        cols,
        rows,
        yolo_mode: (session.kind != SessionKind::Chat).then_some(intent.yolo_mode),
        executable: given(intent.executable),
        model: given(model.into()),
        effort: given(intent.effort),
        ..SpawnSessionMessage::default()
    };
    let mut launch = intent.unattended_launch;
    if !launch.is_zero() {
        launch = launch.with_legacy_defaults();
        msg.effort = Some(launch.effort.clone());
        msg.executable = Some(launch.executable.clone());
    }
    let policy = SpawnPolicy {
        unattended_launch: launch,
        approval_route: intent.approval_route,
        preserve_approval_route: true,
        command: intent.command,
        start: Some(start),
        ..SpawnPolicy::default()
    };
    (msg, policy)
}
