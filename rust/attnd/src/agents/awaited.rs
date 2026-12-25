use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::setting;
use attn_harness::chatlog::Log;
use attn_protocol::{ChatModelMessage, ChatPlaceMessage};
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

pub type SkillsDirsOf = Box<dyn FnOnce(&str) -> Vec<String> + Send>;

impl Daemon {
    /// Puts attn's skills where the harnesses of the plugins read them. No agent reads any yet.
    pub async fn ensure_plugin_skills(&self) {}

    /// Puts the workflow skills into the folders that a plugin names for a home folder. No agent reads any yet.
    pub async fn ensure_enabled_workflow_skills_in(&self, _: SkillsDirsOf) {}

    /// Installs attn's skills for the agents of this machine. None can be launched yet.
    pub async fn ensure_available_agent_skills(&self) {}

    /// Refreshes the workflow skill for the agents of this machine, once the user has installed it. None can be launched yet.
    pub async fn ensure_enabled_workflow_skills(&self) {}

    /// The installed harnesses that take a delegation. None is looked up yet.
    pub async fn available_delegation_harnesses(&self) -> Vec<String> {
        Vec::new()
    }

    /// The log of the chats. None is open yet.
    pub fn chat_log(&self) -> Option<Arc<Log>> {
        None
    }

    /// Starts the agents again that a stop cut on the machine.
    pub async fn revive_recoverable_agents(&self, _: &CancelCtx, _host: &str) {}

    /// Puts the skills of the Attn Stack where the agents of this machine find them, or takes them away. The answer is what
    /// the user has to know. Neither is done yet.
    pub async fn sync_attn_stack(&self, _: bool) -> Result<Option<String>, String> {
        Err(format!(
            "{} is not converted: this daemon does not change it",
            setting::ATTN_STACK_ENABLED
        ))
    }

    /// Follows the setting that the home sent. No home sends one yet.
    pub async fn follow_attn_stack_setting(&self) {}

    /// The harness of a new chat: the chosen one, or the first that is installed. None is looked up yet.
    pub async fn new_chat_harness(&self) -> String {
        self.setting(&setting::NEW_CHAT_HARNESS).trim().into()
    }
}

impl Daemon {
    /// Puts a card in a chat. No chat runs yet, so there is none to put it in.
    pub async fn place_chat_card(&self, _card: ChatPlaceMessage) -> Result<(), HandlerError> {
        Err("no chat runs in this daemon yet".into())
    }

    /// Gives a chat another model or effort. No chat runs yet.
    pub async fn choose_chat_model(&self, _chosen: ChatModelMessage) -> Result<(), HandlerError> {
        Err("no chat runs in this daemon yet".into())
    }

    /// The user wrote in the chat of a session. No chat runs yet.
    pub async fn user_acted_in_chat(&self, _session: &str) {}
}
