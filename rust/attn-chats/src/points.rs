//! The names of the points at which a test pauses or kills the daemon.

pub const CHAT_BATCH_COMMITTING: &str = "chat-batch-committing";
pub const CHAT_BATCH_COMMITTED: &str = "chat-batch-committed";
pub const CHAT_HEARING: &str = "chat-hearing";
pub const CHAT_LINE_WRITTEN: &str = "chat-line-written";
pub const CHAT_RESTS: &str = "chat-rests";
pub const STREAM_JSON_BATCH_COMMITTING: &str = "stream-json-batch-committing";
pub const STREAM_JSON_BATCH_COMMITTED: &str = "stream-json-batch-committed";
pub const STREAM_JSON_MODEL_NOTED: &str = "stream-json-model-noted";
pub const ACP_PROMPT_OWED: &str = "acp-prompt-owed";
pub const ATTNX_SESSION_LOST: &str = "attnx-session-lost";
pub const CHAT_RUN_END_REPORTED: &str = "chat-run-end-reported";
pub const CHAT_AGENT_ENDED: &str = "chat-agent-ended";
pub const CHAT_AGENT_STOPPING: &str = "chat-agent-stopping";
pub const CHAT_AGENT_END_HANDLED: &str = "chat-agent-end-handled";
pub const CHAT_FILES_WENT_BACK: &str = "chat-files-went-back";
pub const CHAT_COMING_BACK: &str = "chat-coming-back";
pub const CHAT_GOING_BACK: &str = "chat-going-back";
pub const CHAT_WENT_BACK: &str = "chat-went-back";
pub const CHAT_SWITCH_LEAVING: &str = "chat-switch-leaving";
pub const CHAT_SWITCH_PARKED: &str = "chat-switch-parked";
pub const CHAT_SWITCH_HELD: &str = "chat-switch-held";
pub const CHAT_PICK_FAILURE_REPORT: &str = "chat-pick-failure-report";
pub const ATTNX_AGENT_NAMED: &str = "attnx-agent-named";
pub const ATTNX_SERVER_LINKED: &str = "attnx-server-linked";
pub const ATTNX_PROFILE_FORGETTING: &str = "attnx-profile-forgetting";
pub const CHAT_MODE_PICK_COMMITTING: &str = "chat-mode-pick-committing";
