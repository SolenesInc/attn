use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_claude_sdk::claudesdk::query::{self, Params, Prompt, Query};
use attn_claude_sdk::claudesdk::{
    Float, OUTPUT_FORMAT_JSON_SCHEMA, Options, OutputFormat, Raw, ResultMessage, SystemPrompt,
    ToolsOption,
};
use attn_foundation::toolhome;
use attn_harness::harness::{
    AGENT_CREDENTIAL_ENV, APPROVED_AGENT_TOOLS, AgentTools, AssistantReply, ConversationFileError,
    ConversationFileSystem, LaunchRequest, McpServer, NoNewAssistantTurn, VerdictAsk,
};
use attn_harness::headless::{
    self, BoundedOutput, Env, TaskFailure, TaskProvider, TaskRequest, TaskResult,
    context_window_cap,
};
use attn_harness::{Error, RawJson};
use attn_rt::files::{self, Fs, Outside};
use attn_rt::golang::text::equal_fold;
use attn_rt::golang::{self, filepath, quote, tolerant_text};
use attn_rt::{CancelCtx, Lifetime, clock, gojson};
use attn_transcript::hooks;
use attn_transcript::transcript::extract_last_assistant_turn_after_last_user;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::time::Instant;

use super::identity::identity;

const CLAUDE_MOD_SOCKET_ENV: &str = "ATTN_CLAUDE_MOD_SOCKET";
const CLAUDE_MOD_STOPS_ENV: &str = "ATTN_CLAUDE_MOD_REPORTS_STOPS";

/// The mod that a launch loads: its folder, and the socket on which attn serves it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ModSpec {
    pub(super) dir: String,
    pub(super) socket: String,
}

const CLAUDE_TRANSCRIPT_RETRY_WINDOW: Duration = Duration::from_secs(2);
const CLAUDE_TRANSCRIPT_RETRY_INTERVAL: Duration = Duration::from_millis(100);
const CLAUDE_TRANSCRIPT_FRESHNESS_SKEW: Duration = Duration::from_secs(5);

const CLAUDE_FOLDER_TRUST_CHOICE: &str = "Yes, I trust this folder";

pub(super) fn shows_folder_trust_question(screen: &str) -> bool {
    without_whitespace(screen).contains(&without_whitespace(CLAUDE_FOLDER_TRUST_CHOICE))
}

fn without_whitespace(text: &str) -> String {
    text.split_whitespace().collect()
}

pub(super) fn build_args(
    executable: &str,
    req: &LaunchRequest,
    hook_settings: &str,
    tools: Option<&AgentTools>,
    plugin_mcp: &[McpServer],
    link: &ModSpec,
) -> Vec<String> {
    let mut args = vec![executable.to_string()];
    let mut add = |words: &[&str]| args.extend(words.iter().map(ToString::to_string));
    if req.conversation.is_empty() && !req.picker {
        add(&["--session-id", &req.terminal]);
    }
    if !hook_settings.trim().is_empty() {
        add(&["--settings", hook_settings]);
    }
    if !link.dir.is_empty() {
        add(&["--plugin-dir", &link.dir]);
    }
    let mcp_config = claude_mcp_config(tools, plugin_mcp);
    if !mcp_config.is_empty() {
        add(&["--mcp-config", &mcp_config]);
    }
    let mut guidance = req.guidance.clone();
    guidance.claude_code_peer_tools = true;
    let instructions = guidance.instructions();
    if !instructions.is_empty() {
        add(&["--append-system-prompt", &instructions]);
        add(&["--system-prompt-snapshot", "off"]);
    }
    let named = |values: &[&str], flag: &'static str| -> Vec<(&'static str, String)> {
        let values = values.iter().map(|value| value.trim());
        let values = values.filter(|value| !value.is_empty());
        values.map(|value| (flag, value.to_string())).collect()
    };
    let options = &req.options;
    let awareness_dirs: Vec<&str> = req.awareness_dirs.iter().map(String::as_str).collect();
    let mut flags = named(&awareness_dirs, "--add-dir");
    flags.extend(named(&[options.model.id()], "--model"));
    flags.extend(named(&[&options.effort], "--effort"));
    for (flag, value) in &flags {
        add(&[flag, value]);
    }
    if !req.unattended.advisor.is_empty() {
        add(&["--advisor", &req.unattended.advisor]);
    }
    if !req.conversation.is_empty() {
        add(&["-r", &req.conversation]);
    } else if req.picker {
        add(&["-r"]);
    }
    if options.yolo {
        add(&["--dangerously-skip-permissions"]);
    } else if options.auto_approve {
        add(&["--permission-mode", "auto"]);
    }
    if !req.initial_prompt.trim().is_empty() {
        add(&["--", &req.initial_prompt]);
    }
    args
}

pub(super) fn build_env(
    req: &LaunchRequest,
    tools: Option<&AgentTools>,
    link: &ModSpec,
) -> Vec<String> {
    let mut env = vec!["CLAUDE_CODE_DISABLE_AGENT_VIEW=1".to_string()];
    if !link.socket.is_empty() {
        env.push(format!("{CLAUDE_MOD_SOCKET_ENV}={}", link.socket));
        env.push(format!("{CLAUDE_MOD_STOPS_ENV}=1"));
    }
    if !req.guidance.crew.is_empty() {
        env.push("CLAUDE_CODE_DISABLE_AUTO_MEMORY=1".into());
    }
    if let Some(tools) = tools {
        env.push(format!("{AGENT_CREDENTIAL_ENV}={}", tools.credential));
    }
    let cap = req.options.context_cap;
    if cap > 0 {
        env.push(format!("CLAUDE_CODE_AUTO_COMPACT_WINDOW={cap}"));
    }
    env
}

const CLAUDE_NATIVE_DEFAULT_TOOLS: [&str; 5] = ["Read", "Write", "Edit", "Grep", "Glob"];

const CLAUDE_HEADLESS_PERMISSION_MODE: &str = "dontAsk";

const CLAUDE_ONE_SHOT_TITLE: &str = "attn one-shot";

/// What claude writes to its errors, kept while it runs.
#[derive(Clone, Default)]
pub(super) struct Stderr(Arc<Mutex<BoundedOutput>>);

impl Stderr {
    pub(super) fn writer(&self) -> Arc<dyn Fn(&str) + Send + Sync> {
        let output = self.0.clone();
        Arc::new(move |line| output.lock().write(line.as_bytes()))
    }

    pub(super) fn text(&self) -> String {
        tolerant_text(self.0.lock().bytes()).into_owned()
    }
}

pub(super) struct ClaudeCli {
    pub(super) life: Lifetime,
}

impl TaskProvider for ClaudeCli {
    fn run_headless_task<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        request: TaskRequest,
    ) -> BoxFuture<'a, Result<TaskResult, TaskFailure>> {
        Box::pin(async move {
            if !headless::enabled() {
                return Err(Error::from(headless::refusal("claude headless task")).into());
            }
            let options = files::outside(move |fs| {
                let options = claude_headless_options(fs, &request);
                options.map(|options| (options, request.prompt))
            });
            let (mut options, prompt) = options.await?;
            let stderr = Stderr::default();
            options.stderr = Some(stderr.writer());
            let params = Params {
                prompt: Prompt::Text(prompt),
                options,
                host_env: None,
                spawn: None,
            };
            let started = query::start(&self.life, ctx, params).await;
            let query =
                started.map_err(|err| headless::failed("", "", &stderr.text(), err.into()))?;
            let answered = claude_task_result(&query, &stderr).await;
            answered.map_err(|failure| *failure)
        })
    }
}

pub(super) async fn claude_task_result(
    query: &Query,
    stderr: &Stderr,
) -> Result<TaskResult, Box<TaskFailure>> {
    let mut result: Option<ResultMessage> = None;
    let mut failed: Option<Error> = None;
    let mut messages = query.messages();
    while let Some(message) = messages.next().await {
        match message {
            Err(err) => failed = Some(err.into()),
            Ok(message) => result = message.result().or(result),
        }
    }
    query.settled().await;
    let result = match (failed, result) {
        (None, Some(result)) if !result.is_error => result,
        (failed, result) => {
            let failed = failed.unwrap_or_else(|| match &result {
                None => "claude ended without a result".into(),
                Some(result) => format!("claude ended the run with {}", result.subtype).into(),
            });
            let failure = claude_headless_failure(result, &stderr.text(), failed);
            return Err(Box::new(failure));
        }
    };
    let meta: ClaudeResultMeta = gojson::read(raw_text(&result).as_bytes()).unwrap_or_default();
    let usage: ClaudeUsage = meta.usage.read().unwrap_or_default();
    let count = |raw: &gojson::Raw| raw.read::<i64>().unwrap_or_default();
    let cache_read_tokens = count(&usage.cache_read_input_tokens);
    let cache_write_tokens = count(&usage.cache_creation_input_tokens);
    Ok(TaskResult {
        text: result.result.trim().into(),
        structured_output: RawJson::new(meta.structured_output.text()),
        total_cost_usd: meta.total_cost_usd.read().unwrap_or_default(),
        num_turns: count(&meta.num_turns),
        model_time: Duration::from_millis(count(&meta.duration_api_ms).max(0) as u64),
        input_tokens: count(&usage.input_tokens) + cache_write_tokens + cache_read_tokens,
        output_tokens: count(&usage.output_tokens),
        cache_read_tokens,
        cache_write_tokens,
        ..TaskResult::default()
    })
}

fn raw_text(result: &ResultMessage) -> &str {
    result.raw.as_ref().map_or("", |raw| raw.get())
}

pub(super) fn claude_headless_options(
    fs: &Outside,
    request: &TaskRequest,
) -> Result<Options, Error> {
    let set = |text: &str| Some(text.trim().to_string()).filter(|text| !text.is_empty());
    let mut options = Options::default();
    options.path_to_claude_code_executable = Some(request.executable.clone());
    options.env = Some(identity(
        &claude_headless_env().environment(fs, &request.user_env),
    ));
    options.setting_sources = Some(Vec::new());
    options.strict_mcp_config = Some(true);
    options.permission_mode = Some(CLAUDE_HEADLESS_PERMISSION_MODE.into());
    options.persist_session = Some(false);
    options.title = Some(CLAUDE_ONE_SHOT_TITLE.into());
    options.cwd = set(&request.work_dir);
    options.model = set(&request.model);
    options.effort = set(&request.reasoning_effort);
    options.max_turns = (request.max_turns > 0).then_some(Float(request.max_turns as f64));
    if let Some(budget) = set(&request.max_budget_usd) {
        let refused = |why| {
            let budget = quote(&budget);
            format!(
                "claude headless task budget {budget}: strconv.ParseFloat: parsing {budget}: {why}"
            )
        };
        let usd: f64 = budget.parse().map_err(|_| refused("invalid syntax"))?;
        if usd.is_infinite() && budget.contains(|c: char| c.is_ascii_digit()) {
            return Err(refused("value out of range").into());
        }
        options.max_budget_usd = Some(Float(usd));
    }
    if !request.output_schema.is_empty() {
        let schema: Raw = RawValue::from_string(request.output_schema.text().into())?;
        options.output_format = Some(OutputFormat {
            format_type: OUTPUT_FORMAT_JSON_SCHEMA.into(),
            schema: Some(schema),
        });
    }
    options.system_prompt = set(&request.system_prompt).map(|system| SystemPrompt {
        prompt: Some(vec![system]),
        ..SystemPrompt::default()
    });
    if request.disable_tools {
        options.tools = Some(ToolsOption::Names(Vec::new()));
    } else if !request.allowed_tools.is_empty() {
        options.allowed_tools = Some(request.allowed_tools.clone());
    } else {
        options.allowed_tools = Some(CLAUDE_NATIVE_DEFAULT_TOOLS.map(String::from).into());
    }
    Ok(options)
}

fn claude_headless_failure(
    result: Option<ResultMessage>,
    stderr: &str,
    cause: Error,
) -> TaskFailure {
    let Some(result) = result else {
        return headless::failed("", "", stderr, cause);
    };
    let reported = format!("{}\n{}", result.result, result.errors.join("\n"));
    let mut failed = headless::failed(reported.trim(), raw_text(&result), stderr, cause);
    let text = result.result.trim();
    if !text.is_empty() {
        let output = format!("result: {text}\n{}", failed.result.failure_output);
        failed.result.failure_output = output.trim().into();
    }
    failed
}

gojson::from_json! {
    struct ClaudeResultMeta {
        | structured_output,
        total_cost_usd,
        num_turns,
        duration_api_ms,
        usage,
    }

    struct ClaudeUsage {
        | input_tokens,
        cache_creation_input_tokens,
        cache_read_input_tokens,
        output_tokens,
    }
}

pub(super) async fn prepare_launch(req: &LaunchRequest) -> Result<(), String> {
    if req.conversation.trim().is_empty() {
        return Ok(());
    }
    let (conversation, dir) = (req.conversation.clone(), req.dir.clone());
    files::outside(move |fs| copy_transcript_for_resume(fs, &conversation, &dir)).await
}

pub(super) fn generate_hooks_config(
    req: &LaunchRequest,
    socket_path: &str,
    wrapper_path: &str,
    has_tools: bool,
) -> String {
    let approved = APPROVED_AGENT_TOOLS.iter().filter(|_| has_tools);
    let allow = approved.map(|tool| format!("mcp__{CLAUDE_AGENT_TOOLS_SERVER}__{tool}"));
    hooks::generate(
        &req.terminal,
        socket_path,
        wrapper_path,
        &req.guidance.intent_map,
        &claude_settings_env(req.options.context_cap),
        &allow.collect::<Vec<_>>(),
    )
}

const CLAUDE_AGENT_TOOLS_SERVER: &str = "attn";

/// The daemon ends a script after 50 s, and its answer has to arrive first.
const CLAUDE_AGENT_TOOLS_TIMEOUT: Duration = Duration::from_mins(1);

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ClaudeMcpServer<'a> {
    Http {
        url: &'a str,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        headers: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        timeout: Option<u128>,
    },
    Stdio {
        command: &'a str,
        #[serde(skip_serializing_if = "<[String]>::is_empty")]
        args: &'a [String],
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        env: &'a BTreeMap<String, String>,
    },
}

pub(super) fn claude_mcp_config(tools: Option<&AgentTools>, plugin_mcp: &[McpServer]) -> String {
    let mut servers = BTreeMap::new();
    for server in plugin_mcp {
        let name = &server.name[..];
        if name.is_empty() || equal_fold(name, CLAUDE_AGENT_TOOLS_SERVER) {
            continue;
        }
        if !server.url.is_empty() {
            let served = ClaudeMcpServer::Http {
                url: &server.url,
                headers: server.headers.clone(),
                timeout: None,
            };
            servers.insert(name, served);
        } else if !server.command.is_empty() {
            let served = ClaudeMcpServer::Stdio {
                command: &server.command,
                args: &server.args,
                env: &server.env,
            };
            servers.insert(name, served);
        }
    }
    if let Some(tools) = tools {
        let bearer = format!("Bearer ${{{AGENT_CREDENTIAL_ENV}}}");
        let served = ClaudeMcpServer::Http {
            url: &tools.url,
            headers: BTreeMap::from([("Authorization".into(), bearer)]),
            timeout: Some(CLAUDE_AGENT_TOOLS_TIMEOUT.as_millis()),
        };
        servers.insert(CLAUDE_AGENT_TOOLS_SERVER, served);
    }
    if servers.is_empty() {
        return String::new();
    }
    golang::json(&BTreeMap::from([("mcpServers", servers)])).unwrap_or_default()
}

fn claude_settings_env(context_cap: i64) -> BTreeMap<String, String> {
    let window = (context_cap > 0).then(|| context_cap.to_string());
    let named = window.map(|window| ("CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(), window));
    named.into_iter().collect()
}

pub(super) fn resume_session_id_from_transcript_path(path: &str) -> String {
    let id = match path.trim() {
        "" => None,
        path => filepath::base(path).strip_suffix(".jsonl"),
    };
    id.unwrap_or_default().trim().into()
}

#[expect(
    clippy::disallowed_methods,
    reason = "it waits for a file that Claude Code writes"
)]
pub(super) async fn extract_last_assistant_with_retry(
    ctx: &CancelCtx,
    transcript_path: &str,
    max_chars: usize,
    ask: &VerdictAsk,
) -> Result<AssistantReply, Error> {
    let deadline = Instant::now() + CLAUDE_TRANSCRIPT_RETRY_WINDOW;
    let judged_turn = ask.judged_turn.trim();
    loop {
        let path = transcript_path.to_string();
        let turn = files::outside(move |fs| {
            extract_last_assistant_turn_after_last_user(fs, &path, max_chars)
        })
        .await;
        if let Ok(turn) = &turn
            && !turn.content.trim().is_empty()
            && ask.owes(turn.timestamp, CLAUDE_TRANSCRIPT_FRESHNESS_SKEW)
        {
            let started = turn.user_timestamp.or(turn.timestamp);
            if started.is_some_and(|started| started > ask.at) {
                return Err(NoNewAssistantTurn.into());
            }
            let uuid = turn.uuid.trim();
            if uuid.is_empty() || uuid != judged_turn {
                return Ok(AssistantReply {
                    text: turn.content.clone(),
                    turn: uuid.into(),
                    at: turn.timestamp,
                });
            }
        }
        if Instant::now() >= deadline {
            return Err(turn.map_or_else(Error::from, |_| NoNewAssistantTurn.into()));
        }
        let _hold_again = clock::let_go(ctx);
        tokio::time::sleep(CLAUDE_TRANSCRIPT_RETRY_INTERVAL).await;
    }
}

const PROJECTS: &str = ".claude/projects";

/// Go's uuid.Parse of a text that it writes the same way.
pub(super) fn is_conversation_id(id: &str) -> bool {
    let mut bytes = id.bytes().enumerate();
    id.len() == 36
        && bytes.all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

pub(super) fn copy_transcript_for_resume(
    fs: &Fs,
    resume_session_id: &str,
    cwd: &str,
) -> Result<(), String> {
    let text = |err: ConversationFileError| err.to_string();
    let home = toolhome::dir()?;
    let files = ConversationFileSystem::open_home(fs, &home).map_err(text)?;
    let mut best = largest_claude_transcript(fs, &files, resume_session_id)?;
    let copy = filepath::join(&[
        &claude_project_dir(cwd),
        &format!("{resume_session_id}.jsonl"),
    ]);
    let dest = filepath::rel(&home, &copy).ok();
    let dest = dest.filter(|dest| filepath::is_local(dest));
    let dest = dest.ok_or_else(|| format!("invalid Claude project directory: {cwd}"))?;
    match files.open(fs, &dest) {
        Ok(existing) => {
            let info = existing.metadata().map_err(|err| err.to_string())?;
            match info.is_file() {
                true => Ok(()),
                false => Err(text(ConversationFileError::NotRegular(dest))),
            }
        }
        Err(err) if !err.not_found() => Err(text(err)),
        Err(_) => {
            #[expect(
                clippy::disallowed_methods,
                reason = "it is the time a file gets, which other programs compare with the time of the machine"
            )]
            let restored = files.restore(fs, &mut best, &dest, SystemTime::now());
            restored.map_err(text)
        }
    }
}

fn largest_claude_transcript(
    fs: &Fs,
    files: &ConversationFileSystem,
    resume_session_id: &str,
) -> Result<File, String> {
    if !is_conversation_id(resume_session_id) {
        return Err(format!(
            "invalid Claude conversation ID: {resume_session_id}"
        ));
    }
    let projects = files.read_dir(fs, PROJECTS);
    let projects = projects.map_err(|err| err.to_string())?;
    let mut best: Option<(File, u64)> = None;
    for project in projects.iter().filter(|project| project.is_dir) {
        let path = format!("{PROJECTS}/{}/{resume_session_id}.jsonl", project.name);
        let Some((candidate, size)) = open_regular(fs, files, &path) else {
            continue;
        };
        if best.as_ref().is_none_or(|(_, largest)| size > *largest) {
            best = Some((candidate, size));
        }
    }
    let none = || format!("resume transcript not found for session {resume_session_id}");
    best.map(|(best, _)| best).ok_or_else(none)
}

fn open_regular(fs: &Fs, files: &ConversationFileSystem, path: &str) -> Option<(File, u64)> {
    let file = files.open(fs, path).ok()?;
    let info = file.metadata().ok()?;
    info.is_file().then_some((file, info.len()))
}

fn claude_project_dir(cwd: &str) -> String {
    let Ok(home) = toolhome::dir() else {
        return String::new();
    };
    let escaped = cwd.replace(['/', '.'], "-");
    filepath::join(&[&home, ".claude", "projects", &escaped])
}

pub(super) fn conversation_files(fs: &Fs, resume_ids: &[String]) -> HashMap<String, Vec<String>> {
    let ids = resume_ids.iter().filter(|id| is_conversation_id(id));
    let requested: HashSet<&str> = ids.map(String::as_str).collect();
    if requested.is_empty() {
        return HashMap::new();
    }
    let Ok(home) = toolhome::dir() else {
        return HashMap::new();
    };
    let inputs = ConversationFileSystem::open_home(fs, &home);
    let Some((inputs, projects)) = inputs.ok().and_then(|inputs| {
        let projects = inputs.read_dir(fs, PROJECTS).ok()?;
        Some((inputs, projects))
    }) else {
        return HashMap::new();
    };
    let mut mains: HashMap<&str, (String, u64)> = HashMap::new();
    let mut auxiliary: HashMap<&str, Vec<String>> = HashMap::new();
    for project in projects.iter().filter(|project| project.is_dir) {
        let project = format!("{PROJECTS}/{}", project.name);
        for entry in inputs.read_dir(fs, &project).unwrap_or_default() {
            let relative = format!("{project}/{}", entry.name);
            if entry.is_dir
                && let Some(id) = requested.get(&entry.name[..])
            {
                let folder = filepath::join(&[&home, &relative]);
                auxiliary.entry(id).or_default().push(folder);
                continue;
            }
            let id = entry.name.strip_suffix(".jsonl");
            let Some(id) = id.and_then(|id| requested.get(id)) else {
                continue;
            };
            let Some((_, size)) = open_regular(fs, &inputs, &relative) else {
                continue;
            };
            if mains.get(id).is_none_or(|(_, largest)| size > *largest) {
                mains.insert(id, (filepath::join(&[&home, &relative]), size));
            }
        }
    }
    let with_auxiliary = mains.into_iter().map(|(id, (main, _))| {
        let mut files = vec![main];
        files.extend(auxiliary.remove(id).unwrap_or_default());
        files.push(filepath::join(&[&home, ".claude", "file-history", id]));
        (id.to_string(), files)
    });
    with_auxiliary.collect()
}

fn claude_headless_env() -> Env {
    let prefixes = [
        "ANTHROPIC_",
        "CLAUDE_CODE_USE_",
        "AWS_",
        "GOOGLE_",
        "AZURE_",
    ];
    Env {
        names: Vec::new(),
        prefixes: prefixes.map(String::from).into(),
        extra: Some(Box::new(|_| {
            let mut extra = vec!["CLAUDE_CODE_DISABLE_AUTO_MEMORY=1".to_string()];
            let window = context_window_cap();
            if window > 0 {
                extra.push(format!("CLAUDE_CODE_AUTO_COMPACT_WINDOW={window}"));
            }
            extra
        })),
    }
}
