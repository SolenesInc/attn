use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::opt::{Float, Obj, Raw, Record, to_raw};
use super::{HookCallback, Options};

pub const HOOK_EVENTS: [&str; 35] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "SessionStart",
    "SessionEnd",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "PermissionRequest",
    "PermissionDenied",
    "Setup",
    "TeammateIdle",
    "TaskCreated",
    "TaskCompleted",
    "Elicitation",
    "ElicitationResult",
    "ConfigChange",
    "WorktreeCreate",
    "WorktreeRemove",
    "InstructionsLoaded",
    "CwdChanged",
    "FileChanged",
    "DirectoryAdded",
    "MessageDisplay",
    "PreSkillShellCommand",
];

pub const EXIT_REASONS: [&str; 5] = ["clear", "resume", "logout", "prompt_input_exit", "other"];

pub const HOOK_ALLOW: &str = "allow";
pub const HOOK_DENY: &str = "deny";
pub const HOOK_ASK: &str = "ask";
pub const HOOK_DEFER: &str = "defer";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SdkHookCallbackMatcher {
    #[serde(skip_serializing_if = "Option::is_none")]
    matcher: Option<String>,
    #[serde(rename = "hookCallbackIds")]
    hook_callback_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout: Option<Float>,
    #[serde(rename = "onFailure", skip_serializing_if = "Option::is_none")]
    on_failure: Option<String>,
}

/// The callbacks by the ids initialize gives them.
pub fn hook_callbacks(o: &Options) -> HashMap<String, HookCallback> {
    register_hooks(o).1
}

fn register_hooks(
    o: &Options,
) -> (
    Record<Vec<SdkHookCallbackMatcher>>,
    HashMap<String, HookCallback>,
) {
    let mut request = Record::new();
    let mut by_id = HashMap::new();
    for (event, matchers) in o.hooks.iter().flat_map(|hooks| hooks.iter()) {
        if matchers.is_empty() {
            continue;
        }
        let groups = matchers
            .iter()
            .map(|m| SdkHookCallbackMatcher {
                matcher: m.matcher.clone(),
                hook_callback_ids: m
                    .hooks
                    .iter()
                    .map(|callback| {
                        let id = format!("hook_{}", by_id.len());
                        by_id.insert(id.clone(), callback.clone());
                        id
                    })
                    .collect(),
                timeout: m.timeout,
                on_failure: m.on_failure.clone(),
            })
            .collect();
        request.push(event.clone(), groups);
    }
    (request, by_id)
}

pub const HOOK_ON_FAILURE_BLOCK: &str = "block";

pub(super) fn hooks_block(o: &Options) -> bool {
    o.hooks
        .iter()
        .flat_map(|hooks| hooks.iter())
        .flat_map(|(_, matchers)| matchers)
        .any(|m| m.on_failure.as_deref() == Some(HOOK_ON_FAILURE_BLOCK))
}

pub(super) fn hooks_applied(answer: Option<&Raw>) -> bool {
    let Some(answer) = answer.and_then(|a| Obj::read(a.get())) else {
        return false;
    };
    let supported = answer.checked::<bool>("hook_on_failure_supported");
    let applied = answer.checked::<Option<bool>>("hooks_applied");
    supported == Some(true) && matches!(applied, Some(None | Some(true)))
}

pub(super) fn init_hooks(o: &Options) -> Option<Raw> {
    o.hooks.as_ref().map(|_| to_raw(&register_hooks(o).0))
}
