use std::fmt;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use attn_foundation::launchenv;
use attn_machine::supervise::{START_DEADLINE, exit_of};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{os_error, to_lower};
use attn_rt::{CancelCtx, golang, process};
use futures_util::future::{BoxFuture, join3};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;

use super::{enabled, refusal};
use crate::harness::{OneShotFailure, OneShotRequest, OneShotResult, OneShotUsage};
use crate::{Error, RawJson, Scratch};

pub const DEFAULT_CONTEXT_WINDOW_CAP: i64 = 128_000;

static CONTEXT_WINDOW_CAP: AtomicI64 = AtomicI64::new(0);

pub fn set_context_window_cap(tokens: i64) {
    CONTEXT_WINDOW_CAP.store(tokens.max(0), Ordering::SeqCst);
}

pub fn context_window_cap() -> i64 {
    CONTEXT_WINDOW_CAP.load(Ordering::SeqCst)
}

const OUTPUT_LIMIT: usize = 1 << 20;

/// Keeps the start of what a program writes, and passes over the rest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoundedOutput(Vec<u8>);

impl BoundedOutput {
    pub fn write(&mut self, bytes: &[u8]) {
        let room = OUTPUT_LIMIT - self.0.len();
        self.0.extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    async fn read_from(&mut self, mut pipe: impl AsyncRead + Unpin) {
        let mut chunk = vec![0; 64 << 10];
        while let Ok(count @ 1..) = pipe.read(&mut chunk).await {
            self.write(&chunk[..count]);
        }
    }
}

const FAILURE_OUTPUT_LIMIT: usize = 4 << 10;

// A cancelled real Claude run returned 50 ms after its kill. Receipt: seed s-jvn7nq, production-launcher-receipts.txt (2026-11-01).
pub const PIPE_DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// One run of a harness's program for a headless task.
pub struct TaskCommand {
    pub executable: String,
    pub args: Vec<String>,
    pub prompt: String,
    pub work_dir: String,
    pub provider: String,
    pub env: Env,
    pub user_env: Vec<String>,
}

#[derive(Debug)]
pub struct TaskRun {
    pub stdout: Vec<u8>,
    pub ended: Result<(), TaskFailure>,
}

/// Why a task gave no answer, with what the harness said and used until then.
#[derive(Debug)]
pub struct TaskFailure {
    pub result: TaskResult,
    pub error: Error,
}

impl From<Error> for TaskFailure {
    fn from(error: Error) -> TaskFailure {
        TaskFailure {
            result: TaskResult::default(),
            error,
        }
    }
}

/// Runs the program to its end, or ends it with all that it started when the context ends. The reported failure is what the
/// program's own output says went wrong.
pub async fn run_command(
    ctx: &CancelCtx,
    command: TaskCommand,
    reported_failure: impl FnOnce(&[u8]) -> String,
) -> TaskRun {
    if !enabled() {
        let refused = refusal(format!("{} headless task", command.provider));
        return TaskRun {
            stdout: Vec::new(),
            ended: Err(Error::from(refused).into()),
        };
    }
    let (mut stdout, mut stderr) = (BoundedOutput::default(), BoundedOutput::default());
    let ended = run_group(ctx, command, &mut stdout, &mut stderr).await;
    let failed = |cause| {
        let reported = reported_failure(stdout.bytes());
        let text = |output: &BoundedOutput| golang::tolerant_text(output.bytes()).into_owned();
        failed(&reported, &text(&stdout), &text(&stderr), cause)
    };
    let ended = ended.map_err(failed);
    TaskRun {
        stdout: stdout.0,
        ended,
    }
}

/// A process group from its start until its leader has been waited for. After that its number may be another's.
struct Group {
    leader: Child,
    id: Option<i32>,
}

impl Group {
    fn kill(&self) {
        if let Some(id) = self.id {
            // SAFETY: kill takes no pointers.
            unsafe {
                libc::kill(-id, libc::SIGKILL);
            }
        }
    }

    async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        let ended = self.leader.wait().await;
        self.id = None;
        ended
    }

    /// Whether it was the context that ended it, and how it ended.
    async fn end(&mut self, ctx: &CancelCtx) -> (Option<Error>, std::io::Result<ExitStatus>) {
        tokio::select! {
            biased;
            ended = self.wait() => (None, ended),
            why = ctx.done() => {
                self.kill();
                (Some(why.into()), self.wait().await)
            }
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

async fn run_group(
    ctx: &CancelCtx,
    command: TaskCommand,
    stdout: &mut BoundedOutput,
    stderr: &mut BoundedOutput,
) -> Result<(), Error> {
    let TaskCommand {
        executable,
        args,
        prompt,
        work_dir,
        env,
        user_env,
        ..
    } = command;
    let name = executable.clone();
    let (program, env) = files::run(move |fs| {
        let program = match name.contains('/') {
            true => Some(name),
            false => launchenv::look_path(fs, &name),
        };
        (program, env.environment(fs, &user_env))
    })
    .await;
    let Some(program) = program else {
        let name = golang::quote(&executable);
        return Err(format!("exec: {name}: executable file not found in $PATH").into());
    };
    if let Some(ended) = ctx.err() {
        return Err(ended.into());
    }
    let mut starting = process::command(&program);
    starting
        .arg0(&executable)
        .args(args)
        .env_clear()
        .envs(env.iter().filter_map(|entry| entry.split_once('=')))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if !work_dir.trim().is_empty() {
        starting.current_dir(work_dir.trim());
    }
    let mut leader = process::spawn(START_DEADLINE, starting)
        .await
        .map_err(|err| format!("fork/exec {program}: {}", os_error(&err)))?;
    let pipes = (
        leader.stdin.take(),
        leader.stdout.take(),
        leader.stderr.take(),
    );
    let id = leader.id().and_then(|id| i32::try_from(id).ok());
    let mut group = Group { leader, id };
    let (Some(mut input), Some(output), Some(errors)) = pipes else {
        return Err("the program started without its pipes".into());
    };
    let feed = async move {
        let _ = input.write_all(prompt.as_bytes()).await;
    };
    let mut talk = std::pin::pin!(join3(
        feed,
        stdout.read_from(output),
        stderr.read_from(errors)
    ));
    let (mut drained, mut end) = (false, std::pin::pin!(group.end(ctx)));
    let (ended_by, status) = loop {
        tokio::select! {
            ended = &mut end => break ended,
            _ = &mut talk, if !drained => drained = true,
        }
    };
    if !drained {
        drained = tokio::time::timeout(PIPE_DRAIN_LIMIT, talk).await.is_ok();
    }
    let error = exit_of(&status).error;
    if !error.is_empty() {
        return Err(error.into());
    }
    if let Some(ended_by) = ended_by {
        return Err(ended_by);
    }
    match drained {
        true => Ok(()),
        false => Err("exec: WaitDelay expired before I/O complete".into()),
    }
}

/// What went wrong with a task's program, in words for the user, and how it ended.
#[derive(Debug)]
struct Diagnosed {
    diagnostics: &'static str,
    cause: Error,
}

impl fmt::Display for Diagnosed {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}: {}", self.diagnostics, self.cause)
    }
}

impl std::error::Error for Diagnosed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.cause)
    }
}

pub fn failed(reported: &str, stdout: &str, stderr: &str, cause: Error) -> TaskFailure {
    let diagnostics = classify_failure(&format!("{reported}\n{stderr}"));
    TaskFailure {
        result: TaskResult {
            diagnostics: diagnostics.into(),
            failure_output: failure_output(stdout, stderr),
            ..TaskResult::default()
        },
        error: Diagnosed { diagnostics, cause }.into(),
    }
}

fn failure_output(stdout: &str, stderr: &str) -> String {
    let written = [("stderr", stderr.trim()), ("stdout", stdout.trim())];
    let written = written.iter().filter(|(_, text)| !text.is_empty());
    let parts = written.map(|(name, text)| format!("{name}: {}", tail(text)));
    parts.collect::<Vec<_>>().join("\n")
}

fn tail(text: &str) -> String {
    if text.len() <= FAILURE_OUTPUT_LIMIT {
        return text.into();
    }
    let kept = &text.as_bytes()[text.len() - FAILURE_OUTPUT_LIMIT..];
    format!("…(truncated) {}", golang::tolerant_text(kept))
}

/// A task's system prompt in a file of its own, or None when it has none.
pub async fn write_system_prompt(request: &TaskRequest) -> Result<Option<Scratch>, Error> {
    let system = request.system_prompt.trim();
    if system.is_empty() {
        return Ok(None);
    }
    let written = write_file("attn-instructions-", ".md", system.into()).await;
    written
        .map(Some)
        .map_err(|err| format!("write the call's instructions: {err}").into())
}

pub async fn write_file(
    prefix: &'static str,
    suffix: &'static str,
    content: Vec<u8>,
) -> Result<Scratch, Error> {
    Scratch::file(prefix, suffix, content).await
}

/// From the environment that is passed on to what is added to it.
pub type Extra = Box<dyn Fn(&[String]) -> Vec<String> + Send>;

/// Which of the user's variables a harness's program gets on top of those that every program gets.
#[derive(Default)]
pub struct Env {
    pub names: Vec<String>,
    pub prefixes: Vec<String>,
    pub extra: Option<Extra>,
}

const BASE_NAMES: [&str; 22] = [
    "HOME",
    "PATH",
    "SHELL",
    "USER",
    "LOGNAME",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "TERM",
    "COLORTERM",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

impl Env {
    pub fn environment(&self, fs: &Fs, user: &[String]) -> Vec<String> {
        let allowed = |name: &str| {
            let mut prefixes = self.prefixes.iter().map(String::as_str).chain(["LC_"]);
            BASE_NAMES.contains(&name)
                || self.names.iter().any(|allowed| allowed == name)
                || prefixes.any(|prefix| name.starts_with(prefix))
        };
        let passed = user.iter().filter(|entry| {
            let name = entry.split_once('=').map(|(name, _)| name);
            name.is_some_and(allowed)
        });
        let mut env: Vec<String> = passed.cloned().collect();
        if let Some(extra) = &self.extra {
            env.extend(extra(&env));
        }
        launchenv::with_active_attn_first(&env, &launchenv::active_attn_executable(fs))
    }
}

pub fn classify_failure(output: &str) -> &'static str {
    let lower = to_lower(output);
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let bad_model = [
        "not found",
        "invalid",
        "unavailable",
        "unsupported",
        "not supported",
        "not exist",
    ];
    if says(&["input_too_large"]) {
        "headless agent input is longer than the harness accepts"
    } else if says(&["connection refused", "connection_failed"]) {
        "headless agent could not reach its model provider"
    } else if says(&[
        "authentication_failed",
        "not logged in",
        "unauthorized",
        "api key",
    ]) {
        "headless agent authentication failed"
    } else if says(&["model"]) && says(&bad_model) {
        "headless agent model is invalid or unavailable"
    } else if says(&["mcp", "tool server", "server failed"]) {
        "headless agent MCP tool server failed"
    } else {
        "headless agent process failed"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskRequest {
    pub executable: String,
    pub model: String,
    pub reasoning_effort: String,
    pub prompt: String,
    pub work_dir: String,
    pub allowed_tools: Vec<String>,
    pub disable_tools: bool,
    pub extra_writable_roots: Vec<String>,
    pub max_turns: i64,
    pub max_budget_usd: String,
    pub output_schema: RawJson,
    pub system_prompt: String,
    pub user_env: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskResult {
    pub diagnostics: String,
    pub failure_output: String,
    pub text: String,
    pub structured_output: RawJson,
    pub total_cost_usd: f64,
    pub num_turns: i64,
    pub model_time: Duration,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
}

pub trait TaskProvider: Send + Sync {
    fn run_headless_task<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        request: TaskRequest,
    ) -> BoxFuture<'a, Result<TaskResult, TaskFailure>>;
}

pub async fn run_one_shot(
    ctx: &CancelCtx,
    provider: &dyn TaskProvider,
    executable: &str,
    user_env: Vec<String>,
    req: OneShotRequest,
) -> Result<OneShotResult, OneShotFailure> {
    let scratch =
        match req.dir.is_empty() {
            true => Some(Scratch::dir("attn-one-shot-").await.map_err(|err| {
                Error::from(format!("create the call's scratch directory: {err}"))
            })?),
            false => None,
        };
    let work_dir = scratch.as_ref().map_or(&req.dir[..], Scratch::path).into();
    let request = TaskRequest {
        executable: executable.into(),
        model: req.model,
        reasoning_effort: req.effort,
        system_prompt: req.system,
        prompt: req.input,
        work_dir,
        disable_tools: true,
        max_turns: req.bound.max_turns,
        max_budget_usd: req.bound.max_cost_usd,
        output_schema: req.schema,
        user_env,
        ..TaskRequest::default()
    };
    let ran = provider.run_headless_task(ctx, request).await;
    ran.map(one_shot_result).map_err(|failure| OneShotFailure {
        result: Box::new(one_shot_result(failure.result)),
        error: failure.error,
    })
}

pub fn one_shot_result(run: TaskResult) -> OneShotResult {
    OneShotResult {
        model: String::new(),
        text: run.text,
        structured: run.structured_output,
        diagnostics: run.diagnostics,
        failure_output: run.failure_output,
        usage: OneShotUsage {
            tokens_in: run.input_tokens,
            tokens_out: run.output_tokens,
            cache_read: run.cache_read_tokens,
            cache_write: run.cache_write_tokens,
            cost_usd: run.total_cost_usd,
            model_time: run.model_time,
            turns: run.num_turns,
        },
    }
}
