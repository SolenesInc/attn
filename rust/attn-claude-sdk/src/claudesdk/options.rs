use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use attn_rt::CancelCtx;
use serde::{Deserialize, Deserializer, Serialize};

use super::opt::present_record;
use super::opt::{Float, Null, Raw, Record, parse, present, present_raw};
use super::{
    AbortController, McpServerConfig, OutputFormat, SessionStore, SpawnOptions, Spawned,
    SystemPrompt, TaskBudget, ThinkingConfig, ToolConfig, ToolPermissionOptions, ToolsOption,
};

pub type CallbackFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// A callback's error is the text the CLI gets.
pub type Answered<T> = CallbackFuture<Result<T, String>>;

/// canUseTool(toolName, input, options); None answers nothing.
pub type CanUseTool = Arc<
    dyn Fn(
            CancelCtx,
            String,
            Raw,
            ToolPermissionOptions,
        ) -> Answered<Option<super::PermissionResult>>
        + Send
        + Sync,
>;

pub type OnElicitation = Arc<dyn Fn(CancelCtx, Raw) -> Answered<Option<Raw>> + Send + Sync>;

pub type OnUserDialog = Arc<dyn Fn(CancelCtx, Raw) -> Answered<Option<Raw>> + Send + Sync>;

/// Answers one hook_callback. None is a hook that returns nothing, as a TypeScript hook with no return statement does,
/// and a JSON null is one that returns null; the SDK answers the CLI for both.
pub type HookCallback =
    Arc<dyn Fn(CancelCtx, Raw, Option<String>) -> Answered<Option<Raw>> + Send + Sync>;

pub type Stderr = Arc<dyn Fn(&str) + Send + Sync>;

pub type SpawnClaudeCodeProcess =
    Arc<dyn Fn(SpawnOptions) -> CallbackFuture<Result<Spawned, super::Error>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct HookCallbackMatcher {
    pub matcher: Option<String>,
    pub hooks: Vec<HookCallback>,
    pub timeout: Option<Float>,
    pub on_failure: Option<String>,
}

/// The SDK's Options type: one field per member of Options in sdk.d.ts, in its order, under its TypeScript name in
/// JSON. A field whose value is code (a callback, an abort controller, a session store, the spawn hook) has no JSON
/// form.
///
/// env None means the environment given to prepare; Some replaces it, as Options.env does.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    #[serde(skip)]
    pub abort_controller: Option<AbortController>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub additional_directories: Option<Vec<String>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub project_config_root: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(
        deserialize_with = "present_record",
        skip_serializing_if = "Option::is_none"
    )]
    pub agents: Option<Record<Raw>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub allowed_tools: Option<Vec<String>>,
    #[serde(skip)]
    pub can_use_tool: Option<CanUseTool>,
    #[serde(
        rename = "continue",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub continue_session: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub disallowed_tools: Option<Vec<String>>,
    #[serde(
        deserialize_with = "present_record",
        skip_serializing_if = "Option::is_none"
    )]
    pub tool_aliases: Option<Record<String>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsOption>,
    #[serde(rename = "env", skip_serializing, deserialize_with = "environment")]
    pub env: Option<Vec<String>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub executable_args: Option<Vec<String>>,
    #[serde(
        deserialize_with = "present_record",
        skip_serializing_if = "Option::is_none"
    )]
    pub extra_args: Option<Record<Null<String>>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub fallback_model: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub enable_file_checkpointing: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub tool_config: Option<ToolConfig>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub fork_session: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub betas: Option<Vec<String>>,
    #[serde(skip)]
    pub hooks: Option<Record<Vec<HookCallbackMatcher>>>,
    #[serde(skip)]
    pub on_elicitation: Option<OnElicitation>,
    #[serde(skip)]
    pub on_user_dialog: Option<OnUserDialog>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub supported_dialog_kinds: Option<Vec<String>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub per_task_stop_affordance: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub ask_when_auto_mode_cannot_check: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub persist_session: Option<bool>,
    #[serde(skip)]
    pub session_store: Option<SessionStore>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub session_store_flush: Option<Raw>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub load_timeout_ms: Option<Float>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub include_hook_events: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub include_partial_messages: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub forward_subagent_text: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub verbatim_prompts: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingConfig>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub max_thinking_tokens: Option<Float>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<Float>,
    #[serde(
        rename = "maxBudgetUsd",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_budget_usd: Option<Float>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub task_budget: Option<TaskBudget>,
    #[serde(
        deserialize_with = "present_record",
        skip_serializing_if = "Option::is_none"
    )]
    pub mcp_servers: Option<Record<McpServerConfig>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub mcp_servers_delivery: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub output_format: Option<OutputFormat>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub path_to_claude_code_executable: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub plan_mode_instructions: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub allow_dangerously_skip_permissions: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub permission_prompt_tool_name: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub permission_prompts: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub plugins: Option<Vec<Raw>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub plugin_delivery: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub prompt_suggestions: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub agent_progress_summaries: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub resume_session_at: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub resume_drops_turn: Option<String>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub sandbox: Option<Raw>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub settings: Option<Raw>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub managed_settings: Option<Raw>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub settings_delivery: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub setting_sources: Option<Vec<String>>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub skills: Option<Raw>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub debug: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub debug_file: Option<String>,
    #[serde(skip)]
    pub stderr: Option<Stderr>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub strict_mcp_config: Option<bool>,
    #[serde(
        deserialize_with = "system_prompt",
        skip_serializing_if = "Option::is_none"
    )]
    pub system_prompt: Option<SystemPrompt>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip)]
    pub spawn_claude_code_process: Option<SpawnClaudeCodeProcess>,

    #[serde(skip)]
    pub(super) await_claim: bool,
}

/// An env object replaces the environment; a variable set to null is left out.
fn environment<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let env = Option::<Record<Null<String>>>::deserialize(d)?;
    Ok(env.map(|env| {
        env.0
            .into_iter()
            .filter_map(|(key, value)| value.get().map(|value| format!("{key}={value}")))
            .collect()
    }))
}

/// A null is a prompt of one empty block, as Go's decoder reads it.
fn system_prompt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SystemPrompt>, D::Error> {
    let value = Raw::deserialize(d)?;
    parse(value.get())
        .map(Some)
        .map_err(serde::de::Error::custom)
}
