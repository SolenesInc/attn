use std::collections::BTreeSet;

use attn_foundation::{launchenv, toolhome};
use attn_harness::harness::{LaunchRequest, resolve_executable as resolve};
use attn_harness::headless::{
    Env, TaskCommand, TaskFailure, TaskProvider, TaskRequest, TaskResult, context_window_cap,
    run_command, write_file, write_system_prompt,
};
use attn_harness::{Error, Scratch};
use attn_rt::CancelCtx;
use attn_rt::gojson::{self, from_json};
use attn_rt::golang::{self, filepath, tolerant_text};
use futures_util::future::BoxFuture;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::harness::{CODEX_DEFAULT_EXECUTABLE, CODEX_EXECUTABLE_ENV_VAR, CODEX_ID};
use super::hooks::CodexSetting;

pub struct CodexCli;

pub fn resolve_executable(configured: &str) -> String {
    resolve(
        CODEX_EXECUTABLE_ENV_VAR,
        configured,
        CODEX_DEFAULT_EXECUTABLE,
    )
}

fn words<const N: usize>(words: [&str; N]) -> [String; N] {
    words.map(String::from)
}

fn effort_args(effort: &str) -> Vec<String> {
    match effort.trim() {
        "" => Vec::new(),
        effort => vec!["-c".into(), format!("model_reasoning_effort=\"{effort}\"")],
    }
}

pub fn build_args(executable: &str, req: &LaunchRequest, remote: &str) -> Vec<String> {
    let mut args = vec![executable.to_string()];
    if !req.conversation.is_empty() {
        args.extend(words(["resume", &req.conversation]));
    } else if req.picker {
        args.push("resume".into());
    }
    args.extend(words([
        "--remote",
        remote,
        "-c",
        "check_for_update_on_startup=false",
        "-C",
        &req.dir,
    ]));
    let model = req.options.model.trim();
    if !model.is_empty() {
        args.extend(words(["--model", model]));
    }
    args.extend(context_window_cap_args(req.options.context_cap));
    args.extend(effort_args(&req.options.effort));
    if !req.initial_prompt.trim().is_empty() {
        args.extend(words(["--", &req.initial_prompt]));
    }
    args
}

pub fn build_env(req: &LaunchRequest, socket_path: &str, wrapper_path: &str) -> Vec<String> {
    let mut env = vec![
        format!("ATTN_TERMINAL_ID={}", req.terminal),
        format!("ATTN_AGENT={CODEX_ID}"),
    ];
    let wrapper = wrapper_path.trim();
    if !wrapper.is_empty() {
        env.push(format!("ATTN_WRAPPER_PATH={wrapper}"));
    }
    if !socket_path.is_empty() {
        env.push(format!("ATTN_SOCKET_PATH={socket_path}"));
    }
    env
}

impl TaskProvider for CodexCli {
    fn run_headless_task<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        request: TaskRequest,
    ) -> BoxFuture<'a, Result<TaskResult, TaskFailure>> {
        Box::pin(async move {
            let window = context_window_cap();
            let schema = write_output_schema(&request).await?;
            let instructions = write_system_prompt(&request).await?;
            let instructions_path = instructions.as_ref().map_or("", Scratch::path);
            let mut args = match request.disable_tools {
                true => tool_free_headless_args(&request, window, instructions_path),
                false => headless_args(&request, window, instructions_path),
            };
            if let Some(schema) = &schema {
                args.extend(words(["--output-schema", schema.path()]));
            }
            args.push(PROMPT_FROM_STDIN.into());
            let command = TaskCommand {
                executable: request.executable,
                args,
                prompt: request.prompt,
                work_dir: request.work_dir,
                provider: "codex".into(),
                env: headless_env(),
                user_env: request.user_env,
            };
            let ran = run_command(ctx, command, reported_failure).await;
            ran.ended?;
            let usage = turn_usage(&ran.stdout);
            Ok(TaskResult {
                text: final_text(&ran.stdout),
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_tokens: usage.cached_input_tokens,
                cache_write_tokens: usage.cache_write_input_tokens,
                ..TaskResult::default()
            })
        })
    }
}

from_json! {
    pub struct TurnUsage {
        pub input_tokens: i64,
        pub cached_input_tokens: i64,
        pub cache_write_input_tokens: i64,
        pub output_tokens: i64,
    }

    struct UsageEvent {
        #[serde(rename = "type")]
        kind: String,
        usage: TurnUsage,
    }

    struct ItemEvent {
        #[serde(rename = "type")]
        kind: String,
        item: Item,
    }

    struct Item {
        #[serde(rename = "type")]
        kind: String,
        text: String,
    }

    struct FailureEvent {
        #[serde(rename = "type")]
        kind: String,
        message: String,
        error: Failure,
    }

    struct Failure {
        message: String,
    }
}

/// The lines that Codex wrote, without those that Go cannot read as an event.
fn events<T: DeserializeOwned>(stdout: &[u8]) -> impl Iterator<Item = T> + '_ {
    let lines = stdout.split(|byte| *byte == b'\n');
    lines.filter_map(|line| gojson::read(tolerant_text(line).trim().as_bytes()))
}

pub fn turn_usage(stdout: &[u8]) -> TurnUsage {
    let completed = events::<UsageEvent>(stdout).filter(|event| event.kind == "turn.completed");
    completed.last().unwrap_or_default().usage
}

async fn write_output_schema(request: &TaskRequest) -> Result<Option<Scratch>, Error> {
    if request.output_schema.is_empty() {
        return Ok(None);
    }
    let schema = request.output_schema.text().into();
    let written = write_file("codex-output-schema-", ".json", schema).await;
    written
        .map(Some)
        .map_err(|err| format!("write Codex output schema: {err}").into())
}

const PROMPT_FROM_STDIN: &str = "-";

const FEATURE_LOCKS: [&str; 14] = [
    "features.apps",
    "features.hooks",
    "features.plugins",
    "features.browser_use",
    "features.in_app_browser",
    "features.computer_use",
    "features.image_generation",
    "features.memories",
    "features.multi_agent",
    "features.goals",
    "features.shell_snapshot",
    "features.standalone_web_search",
    "features.tool_suggest",
    "features.workspace_dependencies",
];

fn off(key: &&str) -> CodexSetting {
    CodexSetting::new(*key, false)
}

fn feature_lock_settings() -> Vec<CodexSetting> {
    FEATURE_LOCKS.iter().map(off).collect()
}

fn no_tool_settings() -> Vec<CodexSetting> {
    let mut settings = vec![CodexSetting::new("approval_policy", "never")];
    settings.extend(
        ["features.shell_tool", "features.unified_exec"]
            .iter()
            .map(off),
    );
    settings.push(CodexSetting::new("web_search", "disabled"));
    let rest = [
        "features.view_image",
        "features.sleep_tool",
        "tools.experimental_request_user_input.enabled",
        "agents.enabled",
        "skills.include_instructions",
        "include_permissions_instructions",
        "include_apps_instructions",
        "include_collaboration_mode_instructions",
        "include_environment_context",
    ];
    settings.extend(rest.iter().map(off));
    settings
}

fn setting_args(settings: &[CodexSetting]) -> Vec<String> {
    let args = settings.iter();
    args.flat_map(|setting| ["-c".into(), setting.override_text()])
        .collect()
}

pub fn codex_tool_free_config(user_mcp_servers: &BTreeSet<String>) -> Map<String, Value> {
    let mut config = Map::new();
    for setting in no_tool_settings()
        .into_iter()
        .chain(feature_lock_settings())
    {
        config.insert(setting.key, setting.value);
    }
    let window = context_window_cap();
    if window > 0 {
        config.insert("model_auto_compact_token_limit".into(), window.into());
    }
    for name in user_mcp_servers {
        config.insert(format!("mcp_servers.{name}.enabled"), false.into());
    }
    config
}

fn context_window_cap_args(window: i64) -> Vec<String> {
    match window {
        ..=0 => Vec::new(),
        _ => vec![
            "-c".into(),
            format!("model_auto_compact_token_limit={window}"),
        ],
    }
}

pub fn final_text(stdout: &[u8]) -> String {
    let said = events::<ItemEvent>(stdout)
        .filter(|event| event.kind == "item.completed" && event.item.kind == "agent_message")
        .map(|event| event.item.text.trim().to_string())
        .filter(|text| !text.is_empty());
    said.last().unwrap_or_default()
}

pub fn reported_failure(stdout: &[u8]) -> String {
    let messages = events::<FailureEvent>(stdout).filter_map(|event| match &event.kind[..] {
        "error" => Some(event.message),
        "turn.failed" => Some(event.error.message),
        _ => None,
    });
    messages.collect::<Vec<_>>().join("\n")
}

const HEADLESS: [&str; 7] = [
    "exec",
    "--json",
    "--ephemeral",
    "--ignore-user-config",
    "--ignore-rules",
    "--strict-config",
    "--skip-git-repo-check",
];

pub fn headless_args(request: &TaskRequest, window: i64, instructions_path: &str) -> Vec<String> {
    let mut args = words(HEADLESS).to_vec();
    args.extend(words([
        "--sandbox",
        "workspace-write",
        "-m",
        request.model.trim(),
        "-c",
        "approval_policy=\"never\"",
    ]));
    args.extend(effort_args(&request.reasoning_effort));
    let roots = request.extra_writable_roots.iter().map(|root| root.trim());
    for root in roots.filter(|root| !root.is_empty()) {
        args.extend(words(["--add-dir", root]));
    }
    args.extend(setting_args(&feature_lock_settings()));
    args.extend(context_window_cap_args(window));
    args.extend(instructions_args(instructions_path));
    args
}

fn instructions_args(instructions_path: &str) -> Vec<String> {
    if instructions_path.is_empty() {
        return Vec::new();
    }
    let path = golang::json(&instructions_path).unwrap_or_default();
    vec!["-c".into(), format!("model_instructions_file={path}")]
}

pub fn tool_free_headless_args(
    request: &TaskRequest,
    window: i64,
    instructions_path: &str,
) -> Vec<String> {
    let mut args = words(HEADLESS).to_vec();
    args.extend(words([
        "--sandbox",
        "read-only",
        "-m",
        request.model.trim(),
    ]));
    args.extend(setting_args(&no_tool_settings()));
    args.extend(effort_args(&request.reasoning_effort));
    args.extend(setting_args(&feature_lock_settings()));
    args.extend(context_window_cap_args(window));
    args.extend(instructions_args(instructions_path));
    args
}

pub fn headless_env() -> Env {
    let names = [
        "CODEX_HOME",
        "CODEX_ACCESS_TOKEN",
        "CODEX_API_KEY",
        "CODEX_CA_CERTIFICATE",
    ];
    Env {
        names: words(names).into(),
        prefixes: words(["OPENAI_", "AZURE_OPENAI_", "AWS_", "GOOGLE_"]).into(),
        extra: Some(Box::new(|passed| {
            if !launchenv::lookup(passed, "CODEX_HOME").trim().is_empty() {
                return Vec::new();
            }
            match toolhome::dir() {
                Ok(home) if !home.trim().is_empty() => {
                    vec![format!("CODEX_HOME={}", filepath::join(&[&home, ".codex"]))]
                }
                _ => Vec::new(),
            }
        })),
    }
}
