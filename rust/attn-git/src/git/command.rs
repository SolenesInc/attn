use std::ffi::{OsStr, OsString};
use std::sync::Arc;
use std::time::Duration;

use attn_rt::golang::url::{Url, UserInfo};
use attn_rt::golang::{duration_string, quote, round};
use attn_rt::{CancelCtx, CtxError};
use bstr::{BString, ByteSlice};
use parking_lot::RwLock;

use super::materialize::authorization_for_git_url;
use crate::Result;
use crate::error::{Cause, Error, Failed};
use crate::process::{self, Answer, Process, Reader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Metadata,
    Status,
    Diff,
    Worktree,
    Network,
    Clone,
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Operation::Metadata => "metadata",
            Operation::Status => "status",
            Operation::Diff => "diff",
            Operation::Worktree => "worktree",
            Operation::Network => "network",
            Operation::Clone => "clone",
        })
    }
}

impl Operation {
    pub(super) fn timeout(self) -> Duration {
        const MINUTE: u64 = 60;
        Duration::from_secs(match self {
            Operation::Status | Operation::Metadata => 2 * MINUTE,
            Operation::Diff => 10 * MINUTE,
            Operation::Worktree | Operation::Network => 30 * MINUTE,
            Operation::Clone => 60 * MINUTE,
        })
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Client;

const SLOW_GIT_LOG_THRESHOLD: Duration = Duration::from_secs(2);

type LogFunc = Arc<dyn Fn(&str) + Send + Sync>;

static LOGF: RwLock<Option<LogFunc>> = RwLock::new(None);

/// It is called on a runtime thread, so it must not wait.
pub fn set_log_func(logf: Option<LogFunc>) {
    *LOGF.write() = logf;
}

/// What selects a repository, and what a caller in another folder must not pass on by accident.
pub const REPOSITORY_ENV: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
];

pub(super) type Env = Vec<(OsString, OsString)>;

#[derive(Default)]
pub(super) struct GitProcess<'a> {
    pub dir: &'a str,
    pub stdin: Option<Vec<u8>>,
    pub combined: bool,
    pub env: Option<Env>,
    pub resolve_git_on_env_path: bool,
    pub read: Option<&'a mut dyn Reader>,
}

pub(super) fn args_of(args: &[&str]) -> Vec<BString> {
    args.iter().map(|arg| BString::from(*arg)).collect()
}

/// What git printed, as text without the space around it.
pub(super) fn trimmed(out: &[u8]) -> String {
    out.trim().to_str_lossy().into_owned()
}

pub(super) fn text(out: &[u8]) -> String {
    out.to_str_lossy().into_owned()
}

pub(super) fn git_output_indicates_disk_full(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("no space left on device") || lower.contains("database or disk is full")
}

pub(super) fn classify_git_failure(failed: &Failed, message: String) -> Error {
    let output = failed.output.to_str_lossy();
    let stderr = failed
        .error
        .exit()
        .map(|exit| exit.stderr.to_str_lossy())
        .unwrap_or_default();
    if git_output_indicates_disk_full(&output) || git_output_indicates_disk_full(&stderr) {
        Error::caused(message, Cause::DiskFull)
    } else {
        Error::new(message)
    }
}

impl Client {
    pub(super) async fn combined_with_http_authorization(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        authorization_url: &str,
        authorization: &str,
        args: &[&str],
    ) -> Result<Vec<u8>, Failed> {
        let env = authorization_for_git_url(authorization_url, authorization)
            .map(|authorization| http_authorization_env(authorization_url, authorization))
            .map_err(|error| Failed {
                output: Vec::new(),
                error,
            })?;
        let process = GitProcess {
            dir,
            combined: true,
            env: Some(merged_env(&env)),
            ..GitProcess::default()
        };
        launch(ctx, op, op.timeout(), process, args_of(args)).await
    }

    pub async fn output(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        args: &[&str],
    ) -> Result<Vec<u8>, Failed> {
        self.output_with_timeout(ctx, op, op.timeout(), dir, args)
            .await
    }

    pub async fn output_in_repository(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        repository: &[(&str, &str)],
        args: &[&str],
    ) -> Result<Vec<u8>, Failed> {
        let process = GitProcess {
            dir,
            env: Some(repository_selected_by(repository)),
            ..GitProcess::default()
        };
        launch(ctx, op, op.timeout(), process, args_of(args)).await
    }

    pub async fn combined(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        args: &[&str],
    ) -> Result<Vec<u8>, Failed> {
        let process = GitProcess {
            dir,
            combined: true,
            ..GitProcess::default()
        };
        launch(ctx, op, op.timeout(), process, args_of(args)).await
    }

    pub async fn no_output(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        args: &[&str],
    ) -> Result<()> {
        self.combined(ctx, op, dir, args).await?;
        Ok(())
    }

    pub async fn output_with_stdin(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        stdin: Vec<u8>,
        args: &[&str],
    ) -> Result<Vec<u8>, Failed> {
        let process = GitProcess {
            dir,
            stdin: Some(stdin),
            ..GitProcess::default()
        };
        launch(ctx, op, op.timeout(), process, args_of(args)).await
    }

    pub async fn output_with_timeout(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        timeout: Duration,
        dir: &str,
        args: &[&str],
    ) -> Result<Vec<u8>, Failed> {
        let process = GitProcess {
            dir,
            ..GitProcess::default()
        };
        launch(ctx, op, timeout, process, args_of(args)).await
    }

    /// The environment with changes to it. A failure carries what git wrote about it.
    pub(super) async fn output_with_env(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        env: &[(&str, &str)],
        stdin: Option<Vec<u8>>,
        args: Vec<BString>,
    ) -> Result<Vec<u8>> {
        let process = GitProcess {
            dir,
            env: Some(merged_env(env)),
            stdin,
            ..GitProcess::default()
        };
        let name = args.first().cloned().unwrap_or_default();
        launch(ctx, op, op.timeout(), process, args)
            .await
            .map_err(|failed| with_stderr(&name.to_str_lossy(), failed.error))
    }

    /// output_with_env for the calls that change nothing in the environment and feed nothing.
    pub(super) async fn ask(
        &self,
        ctx: &CancelCtx,
        op: Operation,
        dir: &str,
        args: &[&str],
    ) -> Result<Vec<u8>> {
        self.output_with_env(ctx, op, dir, &[], None, args_of(args))
            .await
    }
}

pub(super) fn with_stderr(name: &str, err: Error) -> Error {
    let stderr = err.exit().map(|exit| trimmed(&exit.stderr));
    match stderr {
        Some(stderr) if !stderr.is_empty() => err.within(&format!("git {name}: {stderr}")),
        _ => err,
    }
}

pub(super) async fn launch(
    parent: &CancelCtx,
    op: Operation,
    timeout: Duration,
    process: GitProcess<'_>,
    args: Vec<BString>,
) -> Result<Vec<u8>, Failed> {
    let (ctx, guard) = parent.with_timeout(timeout);
    let shown = args.clone();
    let (program, args) = if process.resolve_git_on_env_path {
        let args = std::iter::once("git".into()).chain(args).collect();
        ("/usr/bin/env", args)
    } else {
        ("git", args)
    };
    let started = attn_rt::realtime::stopwatch();
    let (output, failure) = process::run(
        &ctx,
        &|| guard.cancel(),
        Process {
            program,
            args,
            dir: Some(process.dir).filter(|dir| !dir.is_empty()),
            env: process.env,
            stdin: process.stdin,
            answer: match process.read {
                Some(reader) => Answer::Read(reader),
                None if process.combined => Answer::Combined,
                None => Answer::Stdout,
            },
        },
    )
    .await;
    let ended = ctx.err();
    log_git_command(op, process.dir, &shown, started.elapsed(), ended.as_ref());

    let error = if let Some(cause) = parent.err() {
        Error::ended(cause)
    } else if ended == Some(CtxError::DeadlineExceeded) {
        let args: Vec<String> = shown.iter().map(|arg| redact_git_arg(arg)).collect();
        let limit = duration_string(timeout);
        Error::caused(
            format!("git {op} timed out after {limit}: git {}", args.join(" ")),
            Cause::Ended(CtxError::DeadlineExceeded),
        )
    } else {
        match failure {
            Some(error) => error,
            None => return Ok(output),
        }
    };
    Err(Failed { output, error })
}

fn http_authorization_env(authorization_url: &str, authorization: &str) -> Vec<(String, String)> {
    let mut env = vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())];
    if authorization.is_empty() {
        return env;
    }
    let count = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|count| count.parse::<i64>().ok())
        .unwrap_or(0);
    let host = Url::parse(authorization_url).map_or_else(|_| String::new(), |url| url.host_text());
    env.push(("GIT_CONFIG_COUNT".into(), (count + 1).to_string()));
    env.push((
        format!("GIT_CONFIG_KEY_{count}"),
        format!("http.https://{host}/.extraHeader"),
    ));
    env.push((format!("GIT_CONFIG_VALUE_{count}"), authorization.into()));
    env
}

pub(super) fn merged_env<K: AsRef<OsStr>, V: AsRef<OsStr>>(overrides: &[(K, V)]) -> Env {
    let mut env: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    for (name, value) in overrides {
        env.insert(name.as_ref().to_owned(), value.as_ref().to_owned());
    }
    env.into_iter().collect()
}

fn repository_selected_by(repository: &[(&str, &str)]) -> Env {
    let selects = |name: &OsStr| REPOSITORY_ENV.iter().any(|known| name == *known);
    let mut env: Env = std::env::vars_os()
        .filter(|(name, _)| !selects(name))
        .collect();
    let chosen = repository.iter().filter(|(name, _)| selects(name.as_ref()));
    env.extend(chosen.map(|(name, value)| (name.into(), value.into())));
    env
}

fn log_git_command(
    op: Operation,
    dir: &str,
    args: &[BString],
    duration: Duration,
    ended: Option<&CtxError>,
) {
    if duration < SLOW_GIT_LOG_THRESHOLD && ended.is_none() {
        return;
    }
    let Some(logf) = LOGF.read().clone() else {
        return;
    };
    let status = match ended {
        Some(CtxError::DeadlineExceeded) => "timeout",
        _ => "slow",
    };
    let duration = duration_string(round(duration, Duration::from_millis(1)));
    let args: Vec<String> = args.iter().map(|arg| quote(&redact_git_arg(arg))).collect();
    logf(&format!(
        "git command {status}: op={op} duration={duration} dir={dir} args=[{}]",
        args.join(" ")
    ));
}

pub(super) fn redact_git_arg(arg: &[u8]) -> String {
    let arg = arg.to_str_lossy();
    let Ok(mut url) = Url::parse(&arg) else {
        return arg.into_owned();
    };
    if url.host.is_empty() || !matches!(&url.scheme[..], "http" | "https" | "ssh") {
        return arg.into_owned();
    }
    if url.user.is_some() {
        url.user = Some(UserInfo::named("REDACTED"));
    }
    if !url.raw_query.is_empty() {
        url.raw_query = "REDACTED".into();
    }
    if !url.fragment.is_empty() {
        url.set_fragment("REDACTED");
    }
    url.to_string()
}
