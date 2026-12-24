use serde::{Deserialize, Serialize};

use super::Message;
use super::opt::{Float, Raw, lenient, parse};
use super::opt::{lenient_list, present_raw};

pub const COMMAND_QUEUED: &str = "queued";
pub const COMMAND_STARTED: &str = "started";
pub const COMMAND_COMPLETED: &str = "completed";
pub const COMMAND_CANCELLED: &str = "cancelled";

pub const TERMINAL_BLOCKING_LIMIT: &str = "blocking_limit";
pub const TERMINAL_RAPID_REFILL_BREAKER: &str = "rapid_refill_breaker";
pub const TERMINAL_PROMPT_TOO_LONG: &str = "prompt_too_long";
pub const TERMINAL_IMAGE_ERROR: &str = "image_error";
pub const TERMINAL_MODEL_ERROR: &str = "model_error";
pub const TERMINAL_API_ERROR: &str = "api_error";
pub const TERMINAL_MALFORMED_TOOL_USE_EXHAUSTED: &str = "malformed_tool_use_exhausted";
pub const TERMINAL_ABORTED_STREAMING: &str = "aborted_streaming";
pub const TERMINAL_ABORTED_TOOLS: &str = "aborted_tools";
pub const TERMINAL_STOP_HOOK_PREVENTED: &str = "stop_hook_prevented";
pub const TERMINAL_HOOK_STOPPED: &str = "hook_stopped";
pub const TERMINAL_TOOL_DEFERRED: &str = "tool_deferred";
pub const TERMINAL_MAX_TURNS: &str = "max_turns";
pub const TERMINAL_BACKGROUND_REQUESTED: &str = "background_requested";
pub const TERMINAL_CONVERSATION_ENDED: &str = "conversation_ended";
pub const TERMINAL_COMPLETED: &str = "completed";
pub const TERMINAL_BUDGET_EXHAUSTED: &str = "budget_exhausted";
pub const TERMINAL_FIVE_HOUR_LINE_REACHED: &str = "five_hour_line_reached";
pub const TERMINAL_STRUCTURED_OUTPUT_RETRY_EXHAUSTED: &str = "structured_output_retry_exhausted";
pub const TERMINAL_TOOL_DEFERRED_UNAVAILABLE: &str = "tool_deferred_unavailable";
pub const TERMINAL_TURN_SETUP_FAILED: &str = "turn_setup_failed";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandLifecycle {
    #[serde(deserialize_with = "lenient")]
    pub command_uuid: String,
    #[serde(deserialize_with = "lenient")]
    pub state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemInit {
    #[serde(skip)]
    pub raw: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub uuid: String,
    #[serde(deserialize_with = "lenient")]
    pub session_id: String,
    #[serde(deserialize_with = "lenient")]
    pub claude_code_version: String,
    #[serde(deserialize_with = "lenient")]
    pub cwd: String,
    #[serde(deserialize_with = "lenient")]
    pub model: String,
    #[serde(rename = "permissionMode", deserialize_with = "lenient")]
    pub permission_mode: String,
    #[serde(deserialize_with = "lenient_list")]
    pub tools: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Assistant {
    #[serde(skip)]
    pub raw: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub uuid: String,
    #[serde(deserialize_with = "lenient")]
    pub session_id: String,
    #[serde(deserialize_with = "lenient")]
    pub parent_tool_use_id: Option<String>,
    #[serde(deserialize_with = "present_raw")]
    pub message: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub error: String,
    #[serde(deserialize_with = "lenient")]
    pub user_message_uuid: String,
    #[serde(deserialize_with = "lenient_list")]
    pub user_message_uuids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct User {
    #[serde(skip)]
    pub raw: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub uuid: String,
    #[serde(deserialize_with = "lenient")]
    pub session_id: String,
    #[serde(deserialize_with = "lenient")]
    pub parent_tool_use_id: Option<String>,
    #[serde(deserialize_with = "present_raw")]
    pub message: Option<Raw>,
    #[serde(deserialize_with = "present_raw")]
    pub tool_use_result: Option<Raw>,
    #[serde(rename = "isSynthetic", deserialize_with = "lenient")]
    pub is_synthetic: bool,
    #[serde(rename = "isReplay", deserialize_with = "lenient")]
    pub is_replay: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PartialAssistant {
    #[serde(skip)]
    pub raw: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub uuid: String,
    #[serde(deserialize_with = "lenient")]
    pub session_id: String,
    #[serde(deserialize_with = "lenient")]
    pub parent_tool_use_id: Option<String>,
    #[serde(deserialize_with = "present_raw")]
    pub event: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub user_message_uuid: String,
    #[serde(deserialize_with = "lenient_list")]
    pub user_message_uuids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalCommandOutput {
    #[serde(skip)]
    pub raw: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub uuid: String,
    #[serde(deserialize_with = "lenient")]
    pub session_id: String,
    #[serde(deserialize_with = "lenient")]
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultMessage {
    #[serde(skip)]
    pub raw: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub subtype: String,
    #[serde(deserialize_with = "lenient")]
    pub uuid: String,
    #[serde(deserialize_with = "lenient")]
    pub session_id: String,
    #[serde(deserialize_with = "lenient")]
    pub is_error: bool,
    #[serde(deserialize_with = "lenient")]
    pub num_turns: i64,
    #[serde(deserialize_with = "lenient")]
    pub result: String,
    #[serde(deserialize_with = "lenient")]
    pub stop_reason: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub terminal_reason: String,
    #[serde(deserialize_with = "lenient_list")]
    pub errors: Vec<String>,
    #[serde(deserialize_with = "lenient")]
    pub total_cost_usd: Float,
    #[serde(deserialize_with = "present_raw")]
    pub usage: Option<Raw>,
    #[serde(rename = "modelUsage", deserialize_with = "present_raw")]
    pub model_usage: Option<Raw>,
    #[serde(deserialize_with = "present_raw")]
    pub permission_denials: Option<Raw>,
    #[serde(deserialize_with = "present_raw")]
    pub structured_output: Option<Raw>,
    #[serde(deserialize_with = "lenient")]
    pub user_message_uuid: String,
    #[serde(deserialize_with = "lenient_list")]
    pub user_message_uuids: Vec<String>,
}

impl Message {
    /// The view of a message of its kind; a field of another type keeps its zero value, as json.Unmarshal leaves it.
    fn partial<V: Default + serde::de::DeserializeOwned>(&self, of_kind: bool) -> Option<V> {
        of_kind.then(|| parse(self.raw.get()).unwrap_or_default())
    }

    pub fn command_lifecycle(&self) -> Option<CommandLifecycle> {
        self.partial(self.frame_type == "command_lifecycle")
    }

    pub fn system_init(&self) -> Option<SystemInit> {
        let view: SystemInit = self.partial(self.kind() == "system/init")?;
        Some(SystemInit {
            raw: Some(self.raw.clone()),
            ..view
        })
    }

    pub fn assistant(&self) -> Option<Assistant> {
        let view: Assistant = self.partial(self.frame_type == "assistant")?;
        Some(Assistant {
            raw: Some(self.raw.clone()),
            ..view
        })
    }

    pub fn user(&self) -> Option<User> {
        let view: User = self.partial(self.frame_type == "user")?;
        Some(User {
            raw: Some(self.raw.clone()),
            ..view
        })
    }

    pub fn partial_assistant(&self) -> Option<PartialAssistant> {
        let view: PartialAssistant = self.partial(self.frame_type == "stream_event")?;
        Some(PartialAssistant {
            raw: Some(self.raw.clone()),
            ..view
        })
    }

    pub fn local_command_output(&self) -> Option<LocalCommandOutput> {
        let view: LocalCommandOutput =
            self.partial(self.kind() == "system/local_command_output")?;
        Some(LocalCommandOutput {
            raw: Some(self.raw.clone()),
            ..view
        })
    }

    pub fn result(&self) -> Option<ResultMessage> {
        let view: ResultMessage = self.partial(self.frame_type == "result")?;
        Some(ResultMessage {
            raw: Some(self.raw.clone()),
            ..view
        })
    }
}
