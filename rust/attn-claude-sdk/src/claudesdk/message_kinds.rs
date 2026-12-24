use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::opt::zero_list;
use super::opt::{Float, Null, parse, present, zero};
use super::{Error, Message};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KindsState {}

impl Message {
    /// Reads a message of one kind, refusing another kind and a field of another type.
    pub(super) fn view_of<V: DeserializeOwned>(&self, kind: &str) -> Result<V, Error> {
        if self.kind() != kind {
            return Err(Error::Other(format!(
                "claudesdk: a {} message is not {}",
                attn_rt::golang::quote(&self.kind()),
                attn_rt::golang::quote(kind)
            )));
        }
        parse(self.raw.get()).map_err(|e| Error::Other(format!("claudesdk: read {kind}: {e}")))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ActiveGoalMessage {
    pub value: Null<ActiveGoal>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ActiveGoal {
    #[serde(deserialize_with = "zero")]
    pub condition: String,
    #[serde(deserialize_with = "zero")]
    pub iterations: i64,
    #[serde(deserialize_with = "zero")]
    pub set_at: i64,
    #[serde(deserialize_with = "zero")]
    pub tokens_at_start: i64,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub last_reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationResetMessage {
    #[serde(deserialize_with = "zero")]
    pub new_conversation_id: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub user_message_uuid: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptSuggestionMessage {
    #[serde(deserialize_with = "zero")]
    pub suggestion: String,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlRequestProgressMessage {
    #[serde(deserialize_with = "zero")]
    pub request_id: String,
    #[serde(deserialize_with = "zero")]
    pub status: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub attempt: Option<i64>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<i64>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub retry_delay_ms: Option<i64>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub error_status: Null<i64>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesPersistedEvent {
    #[serde(deserialize_with = "zero_list")]
    pub files: Vec<PersistedFile>,
    #[serde(deserialize_with = "zero_list")]
    pub failed: Vec<UnpersistedFile>,
    #[serde(deserialize_with = "zero")]
    pub processed_at: String,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedFile {
    #[serde(deserialize_with = "zero")]
    pub filename: String,
    #[serde(deserialize_with = "zero")]
    pub file_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UnpersistedFile {
    #[serde(deserialize_with = "zero")]
    pub filename: String,
    #[serde(deserialize_with = "zero")]
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InformationalMessage {
    #[serde(deserialize_with = "zero")]
    pub content: String,
    #[serde(deserialize_with = "zero")]
    pub level: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub prevent_continuation: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryRecallMessage {
    #[serde(deserialize_with = "zero")]
    pub mode: String,
    #[serde(deserialize_with = "zero_list")]
    pub memories: Vec<RecalledMemory>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecalledMemory {
    #[serde(deserialize_with = "zero")]
    pub path: String,
    #[serde(deserialize_with = "zero")]
    pub scope: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MirrorErrorMessage {
    #[serde(deserialize_with = "zero")]
    pub error: String,
    #[serde(deserialize_with = "zero")]
    pub key: MirrorErrorKey,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MirrorErrorKey {
    #[serde(rename = "projectKey", deserialize_with = "zero")]
    pub project_key: String,
    #[serde(rename = "sessionId", deserialize_with = "zero")]
    pub session_id: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationMessage {
    #[serde(deserialize_with = "zero")]
    pub key: String,
    #[serde(deserialize_with = "zero")]
    pub text: String,
    #[serde(deserialize_with = "zero")]
    pub priority: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<i64>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThinkingTokensMessage {
    #[serde(deserialize_with = "zero")]
    pub estimated_tokens: i64,
    #[serde(deserialize_with = "zero")]
    pub estimated_tokens_delta: i64,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub user_message_uuid: Option<String>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerShuttingDownMessage {
    #[serde(deserialize_with = "zero")]
    pub reason: String,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolProgressMessage {
    #[serde(deserialize_with = "zero")]
    pub tool_use_id: String,
    #[serde(deserialize_with = "zero")]
    pub tool_name: String,
    pub parent_tool_use_id: Null<String>,
    #[serde(deserialize_with = "zero")]
    pub elapsed_time_seconds: Float,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub heartbeat: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub subagent_retry: Option<ToolProgressSubagentRetry>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolProgressSubagentRetry {
    #[serde(deserialize_with = "zero")]
    pub agent_id: String,
    #[serde(deserialize_with = "zero")]
    pub attempt: i64,
    #[serde(deserialize_with = "zero")]
    pub max_retries: i64,
    #[serde(deserialize_with = "zero")]
    pub retry_delay_ms: i64,
    pub error_status: Null<i64>,
    #[serde(deserialize_with = "zero")]
    pub error_category: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolUseSummaryMessage {
    #[serde(deserialize_with = "zero")]
    pub summary: String,
    #[serde(deserialize_with = "zero_list")]
    pub preceding_tool_use_ids: Vec<String>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionCronSummary {
    #[serde(deserialize_with = "zero")]
    pub id: String,
    #[serde(deserialize_with = "zero")]
    pub schedule: String,
    #[serde(deserialize_with = "zero")]
    pub recurring: bool,
    #[serde(deserialize_with = "zero")]
    pub prompt: String,
}

impl Message {
    pub fn active_goal(&self) -> Result<ActiveGoalMessage, Error> {
        self.view_of("active_goal")
    }

    pub fn conversation_reset(&self) -> Result<ConversationResetMessage, Error> {
        self.view_of("conversation_reset")
    }

    pub fn prompt_suggestion(&self) -> Result<PromptSuggestionMessage, Error> {
        self.view_of("prompt_suggestion")
    }

    pub fn control_request_progress(&self) -> Result<ControlRequestProgressMessage, Error> {
        self.view_of("system/control_request_progress")
    }

    pub fn files_persisted(&self) -> Result<FilesPersistedEvent, Error> {
        self.view_of("system/files_persisted")
    }

    pub fn informational(&self) -> Result<InformationalMessage, Error> {
        self.view_of("system/informational")
    }

    pub fn memory_recall(&self) -> Result<MemoryRecallMessage, Error> {
        self.view_of("system/memory_recall")
    }

    pub fn mirror_error(&self) -> Result<MirrorErrorMessage, Error> {
        self.view_of("system/mirror_error")
    }

    pub fn notification(&self) -> Result<NotificationMessage, Error> {
        self.view_of("system/notification")
    }

    pub fn thinking_tokens(&self) -> Result<ThinkingTokensMessage, Error> {
        self.view_of("system/thinking_tokens")
    }

    pub fn worker_shutting_down(&self) -> Result<WorkerShuttingDownMessage, Error> {
        self.view_of("system/worker_shutting_down")
    }

    pub fn tool_progress(&self) -> Result<ToolProgressMessage, Error> {
        self.view_of("tool_progress")
    }

    pub fn tool_use_summary(&self) -> Result<ToolUseSummaryMessage, Error> {
        self.view_of("tool_use_summary")
    }
}
