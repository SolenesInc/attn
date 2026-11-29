//! Where each repository's last start went, so the launcher offers it first next time.

use attn_protocol::SetSettingMessage;

use crate::State;

fn memory_key(root: &str, host: Option<&str>) -> String {
    format!("new_session_destination_{}_{root}", host.unwrap_or("local"))
}

/// Where a repository's last start went: its main checkout or a new worktree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Memory {
    MainRepo,
    NewWorktree,
}

impl Memory {
    fn value(self) -> &'static str {
        match self {
            Memory::MainRepo => "main_repo",
            Memory::NewWorktree => "new_worktree",
        }
    }
}

pub(crate) fn remembered(state: &State, root: &str, host: Option<&str>) -> Option<Memory> {
    match state.facts.settings.get(&memory_key(root, host))?.trim() {
        "main_repo" => Some(Memory::MainRepo),
        "new_worktree" => Some(Memory::NewWorktree),
        _ => None,
    }
}

/// Writes where the user started in this repository, when that changed.
pub(crate) fn remember(state: &State, root: &str, host: Option<&str>, memory: Memory) {
    if remembered(state, root, host) == Some(memory) {
        return;
    }
    let _ = state.daemon.send(&SetSettingMessage {
        key: memory_key(root, host),
        value: memory.value().into(),
        ..SetSettingMessage::new()
    });
}
