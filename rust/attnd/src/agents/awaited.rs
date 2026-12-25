use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::setting;
use attn_harness::Error;
use attn_harness::chatlog::Log;
use attn_harness::harness::Kind;
use attn_harness::harness::{Choice, Compaction};
use attn_protocol::{ChatModelMessage, ChatPlaceMessage, SessionID, SpawnSessionMessage};
use attn_rt::CancelCtx;
use attn_rt::golang::text::to_lower;

use crate::daemon::{COMMANDS_INSTEAD, Daemon};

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

    /// The installed harnesses that take a delegation.
    pub async fn available_delegation_harnesses(&self) -> Vec<String> {
        let listed = self.delegation_harnesses().await.into_iter();
        let available = listed.filter(|harness| {
            let mut adapters = harness.terminal.iter().chain(&harness.chat);
            adapters.any(|adapter| adapter.available())
        });
        available.map(|harness| harness.id).collect()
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
}

impl Daemon {
    /// Gives a new chat that names no harness the one, the model and the effort that the user chose for new chats.
    pub async fn take_new_chat_default(&self, msg: &mut SpawnSessionMessage) {
        if !msg.agent.trim().is_empty() || msg.kind.as_deref() != Some(Kind::Chat.as_str()) {
            return;
        }
        msg.agent = self.new_chat_harness().await;
        let fields = [
            (&mut msg.model, &setting::NEW_CHAT_MODEL),
            (&mut msg.effort, &setting::NEW_CHAT_EFFORT),
        ];
        for (field, key) in fields {
            if field.as_deref().unwrap_or_default().trim().is_empty() {
                let chosen = self.setting(key).trim().to_string();
                if !chosen.is_empty() {
                    *field = Some(chosen);
                }
            }
        }
    }

    pub async fn new_chat_harness(&self) -> String {
        let chosen = to_lower(self.setting(&setting::NEW_CHAT_HARNESS).trim());
        if !chosen.is_empty() {
            return chosen;
        }
        for harness in self.harnesses().all() {
            if self.offered(&harness.id, Kind::Chat).await {
                return harness.id;
            }
        }
        String::new()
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

    /// Gives a chat the instructions and the tools that it should have now. No chat runs yet.
    pub async fn sync_chat_desired(&self, _session: &str) {}

    /// Moves a chat to another harness. No chat runs yet.
    pub async fn switch_chat(
        &self,
        _: &CancelCtx,
        _session: &str,
        _to: Choice,
    ) -> Result<(), HandlerError> {
        Err("no chat runs in this daemon yet".into())
    }

    /// The chats that the visible apps show. No app opens one yet.
    pub fn seen_chats(&self) -> HashSet<SessionID> {
        HashSet::new()
    }

    /// The user wrote in the chat of a session. No chat runs yet.
    pub async fn user_acted_in_chat(&self, _session: &str) {}
}

/// What attn's own agents add to a harness. None of it is converted.
impl Daemon {
    /// Refuses when attn has no key to run its own agent with.
    pub async fn check_agent_key(&self) -> Result<(), Error> {
        Err(format!("attn's own agent is not converted: {COMMANDS_INSTEAD}").into())
    }

    pub async fn compaction_reported(&self, _: &str, _: Compaction) {}
}
