//! What the messages of the protocol carry.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::json::{Field, Raw, record};

/// The version that attn speaks.
pub const PROTOCOL_VERSION: i64 = 1;

pub const METHOD_INITIALIZE: &str = "initialize";
pub const METHOD_SESSION_NEW: &str = "session/new";
pub const METHOD_SESSION_LOAD: &str = "session/load";
pub const METHOD_SESSION_RESUME: &str = "session/resume";
pub const METHOD_SESSION_PROMPT: &str = "session/prompt";
pub const METHOD_SESSION_CANCEL: &str = "session/cancel";
pub const METHOD_SESSION_REWIND: &str = "session/rewind";
pub const METHOD_SESSION_STEERING: &str = "_session/steering";
pub const METHOD_SET_CONFIG_OPTION: &str = "session/set_config_option";
pub const METHOD_SESSION_UPDATE: &str = "session/update";
pub const METHOD_REQUEST_PERMISSION: &str = "session/request_permission";

/// An auth method that the client runs as the agent's own command, with the method's arguments and variables, in a
/// terminal that the person types in.
pub const AUTH_TERMINAL: &str = "terminal";
/// The notification in which claude-agent-acp 0.115.1 and codex-acp 2.13.0 say, before
/// they answer session/new, whether they are signed in, and as whom.
pub const METHOD_AUTH_STATUS_UPDATE: &str = "auth/status_update";

pub const METHOD_QUOTA_STATUS: &str = "quota/status";
/// The notification that carries the whole answer to quota/status again once it changed.
pub const METHOD_QUOTA_STATUS_UPDATE: &str = "quota/status_update";

pub const AUTH_AUTHENTICATED: &str = "authenticated";
pub const AUTH_UNAUTHENTICATED: &str = "unauthenticated";

pub const SYSTEM_PROMPT_APPEND: &str = "append";
/// The agent needs a sign-in first.
pub const CODE_AUTH_REQUIRED: i64 = -32000;

pub const CATEGORY_MODEL: &str = "model";
pub const CATEGORY_MODE: &str = "mode";
pub const CATEGORY_THOUGHT_LEVEL: &str = "thought_level";

pub const STOP_END_TURN: &str = "end_turn";
pub const STOP_MAX_TOKENS: &str = "max_tokens";
pub const STOP_MAX_TURN_REQUESTS: &str = "max_turn_requests";
pub const STOP_REFUSAL: &str = "refusal";
pub const STOP_CANCELLED: &str = "cancelled";

/// Asks the agent to leave the prompt to the client when no turn runs.
pub const STEERING_PROMPT_REQUIRED: &str = "promptRequired";
pub const STEERING_INJECTED: &str = "injected";

pub const UPDATE_USER_MESSAGE_CHUNK: &str = "user_message_chunk";
pub const UPDATE_AGENT_MESSAGE_CHUNK: &str = "agent_message_chunk";
pub const UPDATE_AGENT_THOUGHT_CHUNK: &str = "agent_thought_chunk";
pub const UPDATE_TOOL_CALL: &str = "tool_call";
pub const UPDATE_TOOL_CALL_UPDATE: &str = "tool_call_update";
pub const UPDATE_PLAN: &str = "plan";
pub const UPDATE_AVAILABLE_COMMANDS: &str = "available_commands_update";
pub const UPDATE_CURRENT_MODE: &str = "current_mode_update";
pub const UPDATE_CONFIG_OPTION: &str = "config_option_update";
pub const UPDATE_SESSION_INFO: &str = "session_info_update";
pub const UPDATE_USAGE: &str = "usage_update";
pub const UPDATE_COMPACTION: &str = "compaction_update";
pub const UPDATE_CURSOR: &str = "cursor_update";

pub const TOOL_READ: &str = "read";
pub const TOOL_EDIT: &str = "edit";
pub const TOOL_DELETE: &str = "delete";
pub const TOOL_MOVE: &str = "move";
pub const TOOL_SEARCH: &str = "search";
pub const TOOL_EXECUTE: &str = "execute";
pub const TOOL_THINK: &str = "think";
pub const TOOL_FETCH: &str = "fetch";
pub const TOOL_OTHER: &str = "other";
pub const TOOL_PENDING: &str = "pending";
pub const TOOL_IN_PROGRESS: &str = "in_progress";
pub const TOOL_COMPLETED: &str = "completed";
pub const TOOL_FAILED: &str = "failed";

pub const COMPACTION_IN_PROGRESS: &str = "in_progress";
pub const COMPACTION_COMPLETED: &str = "completed";
pub const COMPACTION_FAILED: &str = "failed";
pub const COMPACTION_CANCELLED: &str = "cancelled";

pub const ALLOW_ONCE: &str = "allow_once";
pub const ALLOW_ALWAYS: &str = "allow_always";
pub const REJECT_ONCE: &str = "reject_once";
pub const REJECT_ALWAYS: &str = "reject_always";

record! {
    Empty {}

    InitializeParams {
        protocol_version: i64 = "protocolVersion",
        client_capabilities: ClientCapabilities = "clientCapabilities",
        client_info: Option<Implementation> = "clientInfo" skip_serializing_if,
    }

    ClientCapabilities {
        fs: FileSystemCapability = "fs",
        terminal: bool = "terminal",
        auth: Option<AuthCapabilities> = "auth" skip_serializing_if,
        session: Option<ClientSessionCapabilities> = "session" skip_serializing_if,
    }

    ClientSessionCapabilities {
        compaction: Option<Empty> = "compaction" skip_serializing_if,
        cursors: Option<Empty> = "cursors" skip_serializing_if,
        rewind: Option<Empty> = "rewind" skip_serializing_if,
    }

    AuthCapabilities {
        terminal: bool = "terminal",
    }

    FileSystemCapability {
        read_text_file: bool = "readTextFile",
        write_text_file: bool = "writeTextFile",
    }

    Implementation {
        name: String = "name",
        title: String = "title" skip_serializing_if,
        version: String = "version",
    }

    InitializeResult {
        protocol_version: i64 = "protocolVersion",
        agent_capabilities: AgentCapabilities = "agentCapabilities",
        agent_info: Option<Implementation> = "agentInfo" skip_serializing_if,
        auth_methods: Vec<AuthMethod> = "authMethods",
        meta: InitializeMeta = "_meta",
    }

    InitializeMeta {
        steering: SteeringCapability = "steering",
    }

    SteeringCapability {
        supported: bool = "supported",
    }

    AgentCapabilities {
        load_session: bool = "loadSession",
        prompt_capabilities: PromptCapabilities = "promptCapabilities",
        mcp_capabilities: McpCapabilities = "mcpCapabilities",
        session_capabilities: SessionCapabilities = "sessionCapabilities",
        quota: Option<Empty> = "quota" skip_serializing_if,
    }

    /// How much an account has used. It has no pools when nothing limits it, as with an API key.
    QuotaStatus {
        pools: Vec<QuotaPool> = "pools",
    }

    QuotaPool {
        pool_id: String = "poolId",
        meters: Vec<QuotaMeter> = "meters",
    }

    QuotaMeter {
        used_percent: Option<f64> = "usedPercent" skip_serializing_if,
        window: String = "window" skip_serializing_if,
        resets_at: String = "resetsAt" skip_serializing_if,
    }

    PromptCapabilities {
        image: bool = "image",
        audio: bool = "audio",
        embedded_context: bool = "embeddedContext",
    }

    McpCapabilities {
        http: bool = "http",
        sse: bool = "sse",
    }

    SessionCapabilities {
        resume: Option<Raw> = "resume" skip_serializing_if,
        system_prompt: Option<Raw> = "systemPrompt" skip_serializing_if,
    }

    AuthMethod {
        id: String = "id",
        name: String = "name",
        description: String = "description" skip_serializing_if,
        kind: String = "type" skip_serializing_if,
        args: Vec<String> = "args" skip_serializing_if,
        env: BTreeMap<String, String> = "env" skip_serializing_if,
    }

    AuthStatusUpdate {
        state: String = "state",
        accounts: Vec<AuthAccount> = "accounts" skip_serializing_if,
    }

    AuthAccount {
        label: String = "label",
        active: bool = "active",
        description: String = "description" skip_serializing_if,
    }

    NewSessionParams {
        cwd: String = "cwd",
        mcp_servers: Vec<McpServer> = "mcpServers",
        system_prompt: Option<SystemPrompt> = "systemPrompt" skip_serializing_if,
        meta: BTreeMap<String, Value> = "_meta" skip_serializing_if,
    }

    LoadSessionParams {
        session_id: String = "sessionId",
        cwd: String = "cwd",
        mcp_servers: Vec<McpServer> = "mcpServers",
        system_prompt: Option<SystemPrompt> = "systemPrompt" skip_serializing_if,
        meta: BTreeMap<String, Value> = "_meta" skip_serializing_if,
    }

    HttpHeader {
        name: String = "name",
        value: String = "value",
    }

    EnvVar {
        name: String = "name",
        value: String = "value",
    }

    SystemPrompt {
        mode: String = "mode",
        content: Vec<ContentBlock> = "content",
    }

    NewSessionResult {
        session_id: String = "sessionId",
        config_options: Vec<ConfigOption> = "configOptions",
        models: Option<SessionModels> = "models" skip_serializing_if,
        modes: Option<SessionModes> = "modes" skip_serializing_if,
    }

    LoadSessionResult {
        config_options: Vec<ConfigOption> = "configOptions",
        modes: Option<SessionModes> = "modes" skip_serializing_if,
    }

    SessionModels {
        available_models: Vec<ModelInfo> = "availableModels",
        current_model_id: String = "currentModelId" skip_serializing_if,
    }

    ModelInfo {
        model_id: String = "modelId",
        name: String = "name",
        description: String = "description" skip_serializing_if,
    }

    SessionModes {
        current_mode_id: String = "currentModeId",
        available_modes: Vec<SessionMode> = "availableModes",
    }

    SessionMode {
        id: String = "id",
        name: String = "name",
        description: String = "description" skip_serializing_if,
    }

    ConfigOption {
        id: String = "id",
        name: String = "name",
        description: String = "description" skip_serializing_if,
        category: String = "category" skip_serializing_if,
        kind: String = "type",
        current_value: Raw = "currentValue",
        options: Vec<ConfigOptionValue> = "options" skip_serializing_if,
    }

    ConfigOptionValue {
        value: String = "value",
        name: String = "name",
        description: String = "description" skip_serializing_if,
    }

    SetConfigOptionParams {
        session_id: String = "sessionId",
        config_id: String = "configId",
        value: String = "value",
    }

    SetConfigOptionResult {
        config_options: Vec<ConfigOption> = "configOptions",
    }

    PromptParams {
        session_id: String = "sessionId",
        prompt: Vec<ContentBlock> = "prompt",
    }

    PromptResult {
        stop_reason: String = "stopReason",
        usage: Option<Usage> = "usage" skip_serializing_if,
    }

    Usage {
        input_tokens: i64 = "inputTokens",
        output_tokens: i64 = "outputTokens",
        cached_read_tokens: i64 = "cachedReadTokens" skip_serializing_if,
        cached_write_tokens: i64 = "cachedWriteTokens" skip_serializing_if,
        thought_tokens: i64 = "thoughtTokens" skip_serializing_if,
        total_tokens: i64 = "totalTokens",
    }

    /// Asks codex-acp 2.13.0, OpenCode 2.4.5 and pi-acp 0.0.36 to add a prompt to the turn that runs.
    SteeringParams {
        session_id: String = "sessionId",
        prompt: Vec<ContentBlock> = "prompt",
        meta: SteeringMeta = "_meta",
    }

    SteeringMeta {
        steering: SteeringIdle = "steering",
    }

    SteeringIdle {
        idle_behavior: String = "idleBehavior",
    }

    SteeringResult {
        outcome: String = "outcome",
        reason: String = "reason" skip_serializing_if,
    }

    CancelParams {
        session_id: String = "sessionId",
    }

    RewindParams {
        session_id: String = "sessionId",
        cursor_id: String = "cursorId",
    }

    ContentBlock {
        kind: String = "type",
        text: String = "text" skip_serializing_if,
        mime_type: String = "mimeType" skip_serializing_if,
        data: String = "data" skip_serializing_if,
        uri: String = "uri" skip_serializing_if,
    }

    SessionNotification {
        session_id: String = "sessionId",
        update: SessionUpdate = "update",
    }

    ContentChunk {
        content: ContentBlock = "content",
        message_id: String = "messageId" skip_serializing_if,
    }

    ToolCall {
        tool_call_id: String = "toolCallId",
        name: String = "name" skip_serializing_if,
        title: Option<String> = "title" skip_serializing_if,
        kind: Option<String> = "kind" skip_serializing_if,
        status: Option<String> = "status" skip_serializing_if,
        raw_input: Raw = "rawInput" skip_serializing_if,
        raw_output: Raw = "rawOutput" skip_serializing_if,
        content: Vec<ToolCallContent> = "content" skip_serializing_if,
        locations: Vec<ToolLocation> = "locations" skip_serializing_if,
        meta: Raw = "_meta" skip_serializing_if,
    }

    ToolCallContent {
        kind: String = "type",
        content: Option<ContentBlock> = "content" skip_serializing_if,
        path: String = "path" skip_serializing_if,
        old_text: Option<String> = "oldText" skip_serializing_if,
        new_text: String = "newText" skip_serializing_if,
        terminal_id: String = "terminalId" skip_serializing_if,
    }

    ToolLocation {
        path: String = "path",
        line: Option<i64> = "line" skip_serializing_if,
    }

    Plan {
        entries: Vec<PlanEntry> = "entries",
    }

    PlanEntry {
        content: String = "content",
        priority: String = "priority",
        status: String = "status",
    }

    UsageUpdate {
        used: i64 = "used",
        size: i64 = "size",
        cost: Option<Cost> = "cost" skip_serializing_if,
        meta: Raw = "_meta" skip_serializing_if,
    }

    Cost {
        amount: f64 = "amount",
        currency: String = "currency",
    }

    CompactionUpdate {
        compaction_id: String = "compactionId",
        status: String = "status",
        error: String = "error" skip_serializing_if,
    }

    /// A place in the session, and what can be done there.
    CursorUpdate {
        cursor_id: String = "cursorId",
        capabilities: Option<CursorCapabilities> = "capabilities" skip_serializing_if,
    }

    CursorCapabilities {
        rewind: Option<Empty> = "rewind" skip_serializing_if,
    }

    SessionInfoUpdate {
        title: Option<String> = "title" skip_serializing_if,
        updated_at: String = "updatedAt" skip_serializing_if,
        meta: Raw = "_meta" skip_serializing_if,
    }

    ConfigOptionUpdate {
        config_options: Vec<ConfigOption> = "configOptions",
    }

    CurrentModeUpdate {
        current_mode_id: String = "currentModeId",
    }

    AvailableCommandsUpdate {
        available_commands: Vec<AvailableCommand> = "availableCommands",
    }

    AvailableCommand {
        name: String = "name",
        description: String = "description",
        input: Option<AvailableCommandInput> = "input" skip_serializing_if,
    }

    AvailableCommandInput {
        hint: String = "hint" skip_serializing_if,
    }

    RequestPermissionParams {
        session_id: String = "sessionId",
        tool_call: ToolCall = "toolCall",
        options: Vec<PermissionOption> = "options",
    }

    PermissionOption {
        option_id: String = "optionId",
        name: String = "name",
        kind: String = "kind",
    }

    RequestPermissionResult {
        outcome: PermissionOutcome = "outcome",
    }

    PermissionOutcome {
        outcome: String = "outcome",
        option_id: String = "optionId" skip_serializing_if,
    }
}

impl ContentBlock {
    pub fn text(text: &str) -> ContentBlock {
        ContentBlock {
            kind: "text".into(),
            text: text.into(),
            ..ContentBlock::default()
        }
    }

    pub fn image(mime_type: &str, data: &str) -> ContentBlock {
        ContentBlock {
            kind: "image".into(),
            mime_type: mime_type.into(),
            data: data.into(),
            ..ContentBlock::default()
        }
    }
}

/// A server that the agent starts when it has a command and no kind, and one that the agent calls at an address otherwise.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct McpServer {
    #[serde(rename = "type", deserialize_with = "Field::read")]
    pub kind: String,
    #[serde(deserialize_with = "Field::read")]
    pub name: String,
    #[serde(deserialize_with = "Field::read")]
    pub url: String,
    #[serde(deserialize_with = "Field::read")]
    pub headers: Vec<HttpHeader>,
    #[serde(deserialize_with = "Field::read")]
    pub command: String,
    #[serde(deserialize_with = "Field::read")]
    pub args: Vec<String>,
    #[serde(deserialize_with = "Field::read")]
    pub env: Vec<EnvVar>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum WrittenServer<'a> {
    Started {
        name: &'a str,
        command: &'a str,
        args: &'a [String],
        env: &'a [EnvVar],
    },
    Called {
        r#type: &'a str,
        name: &'a str,
        url: &'a str,
        headers: &'a [HttpHeader],
    },
}

impl Serialize for McpServer {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let written = if !self.command.is_empty() && self.kind.is_empty() {
            WrittenServer::Started {
                name: &self.name,
                command: &self.command,
                args: &self.args,
                env: &self.env,
            }
        } else {
            WrittenServer::Called {
                r#type: &self.kind,
                name: &self.name,
                url: &self.url,
                headers: &self.headers,
            }
        };
        written.serialize(to)
    }
}

record! {
    UpdateHead {
        kind: String = "sessionUpdate",
    }
}

/// A session/update as the agent sent it. `decode` reads the kinds that attn knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionUpdate {
    pub kind: String,
    raw: Raw,
}

impl<'de> Deserialize<'de> for SessionUpdate {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<SessionUpdate, D::Error> {
        let raw = Raw::deserialize(from)?;
        let head: UpdateHead = raw.read_object().map_err(serde::de::Error::custom)?;
        Ok(SessionUpdate {
            kind: head.kind,
            raw,
        })
    }
}

impl Serialize for SessionUpdate {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        self.raw.serialize(to)
    }
}

impl Field for SessionUpdate {
    fn read<'de, D: Deserializer<'de>>(from: D) -> Result<SessionUpdate, D::Error> {
        SessionUpdate::deserialize(from)
    }

    fn is_zero(&self) -> bool {
        self.raw.is_missing()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decoded {
    Chunk(ContentChunk),
    ToolCall(Box<ToolCall>),
    Plan(Plan),
    Usage(UsageUpdate),
    SessionInfo(SessionInfoUpdate),
    ConfigOption(ConfigOptionUpdate),
    CurrentMode(CurrentModeUpdate),
    AvailableCommands(AvailableCommandsUpdate),
    Compaction(CompactionUpdate),
    Cursor(CursorUpdate),
}

impl SessionUpdate {
    /// Nothing for a kind that attn does not know.
    pub fn decode(&self) -> Result<Option<Decoded>, String> {
        let raw = &self.raw;
        let decoded = match &self.kind[..] {
            UPDATE_USER_MESSAGE_CHUNK | UPDATE_AGENT_MESSAGE_CHUNK | UPDATE_AGENT_THOUGHT_CHUNK => {
                raw.read_object().map(Decoded::Chunk)
            }
            UPDATE_TOOL_CALL | UPDATE_TOOL_CALL_UPDATE => raw
                .read_object()
                .map(|call| Decoded::ToolCall(Box::new(call))),
            UPDATE_PLAN => raw.read_object().map(Decoded::Plan),
            UPDATE_USAGE => raw.read_object().map(Decoded::Usage),
            UPDATE_SESSION_INFO => raw.read_object().map(Decoded::SessionInfo),
            UPDATE_CONFIG_OPTION => raw.read_object().map(Decoded::ConfigOption),
            UPDATE_CURRENT_MODE => raw.read_object().map(Decoded::CurrentMode),
            UPDATE_AVAILABLE_COMMANDS => raw.read_object().map(Decoded::AvailableCommands),
            UPDATE_COMPACTION => raw.read_object().map(Decoded::Compaction),
            UPDATE_CURSOR => raw.read_object().map(Decoded::Cursor),
            _ => return Ok(None),
        };
        decoded
            .map(Some)
            .map_err(|err| format!("acp: {}: {err}", self.kind))
    }
}

record! {
    ToolMeta {
        claude_code: ClaudeCodeMeta = "claudeCode",
    }

    ClaudeCodeMeta {
        tool_response: ToolResponse = "toolResponse",
    }

    ToolResponse {
        background_task_id: String = "backgroundTaskId",
    }

    UsageMeta {
        model: String = "_claude/model",
    }
}

impl ToolCall {
    pub fn ended(&self) -> bool {
        matches!(self.status.as_deref(), Some(TOOL_COMPLETED | TOOL_FAILED))
    }

    pub fn background_task(&self) -> String {
        let meta: ToolMeta = self.meta.read_object().unwrap_or_default();
        meta.claude_code.tool_response.background_task_id
    }
}

impl UsageUpdate {
    pub fn model(&self) -> String {
        let meta: UsageMeta = self.meta.read_object().unwrap_or_default();
        meta.model
    }
}
