use std::io;

use attn_rt::CancelCtx;
use tokio::io::{AsyncRead, AsyncWrite};

use super::*;

/// How to start the CLI for one query: the executable, its arguments after the executable, its environment as K=V
/// pairs, and its working directory, empty for the caller's own.
#[derive(Clone)]
pub struct Launch {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<String>,
    pub dir: String,

    pub(super) options: Options,
    pub(super) initialize: Raw,
}

#[derive(Clone)]
pub struct SpawnOptions {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<String>,
    pub signal: CancelCtx,
}

/// A CLI the spawn hook started, as the parts its driver owns.
pub struct Spawned {
    pub stdin: Box<dyn AsyncWrite + Send + Unpin>,
    pub stdout: Box<dyn AsyncRead + Send + Unpin>,
    pub stderr: Box<dyn AsyncRead + Send + Unpin>,
    pub signal: Box<dyn Fn(i32) -> io::Result<()> + Send + Sync>,
    /// Ready once the process ended.
    pub exit: CallbackFuture<Exit>,
}

/// A process's exit code, or the signal that ended it.
#[derive(Debug, Clone, Default)]
pub struct Exit {
    pub code: Option<i64>,
    pub signal: String,
}

pub async fn prepare(o: Options, host_env: &[String]) -> Result<Launch, Error> {
    prepare_launch(o, host_env, false).await
}

pub async fn prepare_startup(o: Options, host_env: &[String]) -> Result<Launch, Error> {
    prepare_launch(o, host_env, true).await
}

pub(super) async fn prepare_launch(
    o: Options,
    host_env: &[String],
    startup: bool,
) -> Result<Launch, Error> {
    for refuse in REFUSALS {
        refuse(&o)?;
    }
    let args = ARGV_TABLE.iter().flat_map(|row| (row.emit)(&o)).collect();
    let mut environ = Environ::new(&o, host_env, startup);
    for row in ENV_TABLE {
        (row.apply)(&o, &mut environ);
    }
    let initialize = initialize_request(&o).await;
    Ok(Launch {
        command: o
            .path_to_claude_code_executable
            .clone()
            .unwrap_or_else(|| "claude".to_string()),
        args,
        env: environ.vars,
        dir: o.cwd.clone().unwrap_or_default(),
        options: o,
        initialize,
    })
}

/// Each family's checks of Options that the SDK refuses before it starts a CLI.
const REFUSALS: [fn(&Options) -> Result<(), Error>; 5] = [
    refuse_spawn,
    refuse_settings,
    refuse_sessions,
    refuse_mcp,
    refuse_permissions,
];

/// One place in the SDK's argv: rows names the manifest rows it shows as, and emit writes its tokens, none when its
/// options are absent. ARGV_TABLE is in the order the SDK writes argv, as the options sweep (corpus/sweep.jsonl) and
/// the recordings show it; rows no case shows together keep an order no case contradicts.
pub struct ArgvRow {
    pub rows: &'static [&'static str],
    pub family: &'static str,
    emit: fn(&Options) -> Vec<String>,
}

macro_rules! argv_table {
    ($(([$($row:literal),+], $family:literal, $emit:ident)),* $(,)?) => {
        pub const ARGV_TABLE: &[ArgvRow] = &[
            $(ArgvRow { rows: &[$($row),+], family: $family, emit: $emit }),*
        ];
    };
}

argv_table![
    (
        ["member:Options.executableArgs"],
        "spawn",
        argv_executable_args
    ),
    (
        ["capture.argv:--output-format+"],
        "spawn",
        argv_output_format
    ),
    (["capture.argv:--verbose"], "spawn", argv_verbose),
    (["capture.argv:--input-format+"], "spawn", argv_input_format),
    (["capture.argv:--thinking="], "spawn", argv_thinking),
    (
        ["capture.argv:--max-thinking-tokens="],
        "spawn",
        argv_max_thinking_tokens
    ),
    (
        ["capture.argv:--thinking-display="],
        "spawn",
        argv_thinking_display
    ),
    (["capture.argv:--effort="], "spawn", argv_effort),
    (["capture.argv:--max-turns="], "spawn", argv_max_turns),
    (
        ["capture.argv:--max-budget-usd="],
        "spawn",
        argv_max_budget_usd
    ),
    (["capture.argv:--task-budget="], "spawn", argv_task_budget),
    (["capture.argv:--model="], "spawn", argv_model),
    (["capture.argv:--betas="], "spawn", argv_betas),
    (["capture.argv:--agent="], "settings", argv_agent),
    (["capture.argv:--debug"], "spawn", argv_debug),
    (["capture.argv:--json-schema="], "spawn", argv_json_schema),
    (["capture.argv:--debug-file="], "spawn", argv_debug_file),
    (
        ["capture.argv:--permission-prompt-tool="],
        "spawn",
        argv_permission_prompt_tool
    ),
    (
        ["capture.argv:--permission-prompts="],
        "permissions",
        argv_permission_prompts
    ),
    (["capture.argv:--continue"], "sessions", argv_continue),
    (["capture.argv:--mcp-config+"], "mcp", argv_mcp_config),
    (["capture.argv:--resume="], "sessions", argv_resume),
    (
        ["capture.argv:--allowedTools="],
        "settings",
        argv_allowed_tools
    ),
    (
        ["capture.argv:--disallowedTools="],
        "spawn",
        argv_disallowed_tools
    ),
    (["capture.argv:--tools="], "spawn", argv_tools),
    (
        ["capture.argv:--setting-sources="],
        "settings",
        argv_setting_sources
    ),
    (
        ["capture.argv:--strict-mcp-config"],
        "mcp",
        argv_strict_mcp_config
    ),
    (
        ["capture.argv:--permission-mode="],
        "spawn",
        argv_permission_mode
    ),
    (
        ["capture.argv:--allow-dangerously-skip-permissions"],
        "permissions",
        argv_allow_dangerously_skip_permissions
    ),
    (
        ["capture.argv:--fallback-model="],
        "errors",
        argv_fallback_model
    ),
    (
        ["capture.argv:--include-hook-events"],
        "spawn",
        argv_include_hook_events
    ),
    (
        ["capture.argv:--include-partial-messages"],
        "spawn",
        argv_include_partial_messages
    ),
    (["capture.argv:--add-dir="], "spawn", argv_add_dir),
    (
        ["capture.argv:--project-config-root="],
        "spawn",
        argv_project_config_root
    ),
    (
        ["capture.argv:--await-initialize"],
        "mcp",
        argv_await_initialize
    ),
    (
        ["capture.argv:--initialize-fields="],
        "settings",
        argv_initialize_fields
    ),
    (["capture.argv:--plugin-dir="], "settings", argv_plugin_dir),
    (
        ["capture.argv:--fork-session"],
        "sessions",
        argv_fork_session
    ),
    (
        ["capture.argv:--plugin-dir-no-mcp="],
        "settings",
        argv_plugin_dir_no_mcp
    ),
    (
        ["capture.argv:--resume-session-at="],
        "sessions",
        argv_resume_session_at
    ),
    (
        ["capture.argv:--resume-drops-turn="],
        "sessions",
        argv_resume_drops_turn
    ),
    (
        ["capture.argv:--no-session-persistence"],
        "sessions",
        argv_no_session_persistence
    ),
    (["capture.argv:--session-id="], "sessions", argv_session_id),
    (
        ["capture.argv:--managed-settings+"],
        "settings",
        argv_managed_settings
    ),
    (
        [
            "member:Options.extraArgs",
            "capture.argv:--name+",
            "capture.argv:--replay-user-messages"
        ],
        "spawn",
        argv_extra_args
    ),
    (["capture.argv:--settings+"], "settings", argv_settings),
    (
        ["capture.argv:--await-claim"],
        "lifecycle",
        argv_await_claim
    ),
];

/// One of the SDK's rules for the CLI's environment, named by the capture row that shows it.
pub struct EnvRow {
    pub row: &'static str,
    pub family: &'static str,
    apply: fn(&Options, &mut Environ),
}

macro_rules! env_table {
    ($(($name:literal, $family:literal, $apply:ident)),* $(,)?) => {
        pub const ENV_TABLE: &[EnvRow] = &[
            $(EnvRow { row: concat!("capture.env:", $name), family: $family, apply: $apply }),*
        ];
    };
}

env_table![
    (
        "BUN_ENABLE_CRASH_REPORTING",
        "spawn",
        env_bun_enable_crash_reporting
    ),
    ("CLAUDE_AGENT_SDK_CLIENT_APP", "spawn", env_left_alone),
    (
        "CLAUDE_AGENT_SDK_VERSION",
        "spawn",
        env_claude_agent_sdk_version
    ),
    (
        "CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES",
        "spawn",
        env_claude_code_agent_progress_summaries
    ),
    (
        "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING",
        "sessions",
        env_claude_code_enable_sdk_file_checkpointing
    ),
    (
        "CLAUDE_CODE_ENTRYPOINT",
        "spawn",
        env_claude_code_entrypoint
    ),
    (
        "CLAUDE_CODE_QUESTION_EXTENDED",
        "spawn",
        env_claude_code_question_extended
    ),
    (
        "CLAUDE_CODE_QUESTION_OPTIONAL_DESCRIPTIONS",
        "spawn",
        env_claude_code_question_optional_descriptions
    ),
    (
        "CLAUDE_CODE_QUESTION_PREVIEW_FORMAT",
        "spawn",
        env_claude_code_question_preview_format
    ),
    (
        "CLAUDE_CODE_SDK_READS_SESSION_STATE",
        "spawn",
        env_claude_code_sdk_reads_session_state
    ),
    (
        "CLAUDE_CODE_SDK_READS_STARTUP_MARKS",
        "spawn",
        env_claude_code_sdk_reads_startup_marks
    ),
    (
        "Claude_Code_Sdk_Reads_Session_State",
        "spawn",
        env_left_alone
    ),
    ("DEBUG", "spawn", env_debug),
    ("EMPTY_VALUE", "spawn", env_left_alone),
    ("NODE_OPTIONS", "spawn", env_node_options),
    (
        "NoDefaultCurrentDirectoryInExePath",
        "spawn",
        env_no_default_current_directory_in_exe_path
    ),
    ("PARENT_ONLY", "spawn", env_left_alone),
    ("USER", "spawn", env_left_alone),
];
