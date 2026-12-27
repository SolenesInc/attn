//! Go's os/exec, as the packages of this crate use it. A context that ends kills the process, and the call returns once
//! every holder of its pipes has let go, or after the delay that the caller allows for that.

use std::io;
use std::os::fd::OwnedFd;
use std::pin::pin;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use attn_foundation::launchenv;
use attn_machine::supervise::exit_of;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{filepath, quote};
use attn_rt::process::{command, kill_group, reap_group};
use attn_rt::{CancelCtx, CtxError, files};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::unix::pipe;
use tokio::process::Child;
use tokio::time::Instant;

/// A process with no limit still needs one for its start. A year is past every start that ends.
const NO_LIMIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);

pub(crate) struct Tool<'a> {
    pub program: &'a str,
    pub args: Vec<String>,
    pub dir: Option<&'a str>,
    /// None inherits the environment.
    pub env: Option<&'a [String]>,
    /// It leads a group of its own, and all of that is killed with it.
    pub group: bool,
}

impl<'a> Tool<'a> {
    pub fn new(program: &'a str, args: impl IntoIterator<Item = impl Into<String>>) -> Tool<'a> {
        Tool {
            program,
            args: args.into_iter().map(Into::into).collect(),
            dir: None,
            env: None,
            group: false,
        }
    }
}

/// How a process failed, or why it did not start.
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    /// -1 for one that did not start or that a signal ended.
    pub code: i32,
    pub text: String,
    /// Why the context had ended before the process could start.
    pub ended: Option<CtxError>,
}

impl From<String> for Failure {
    fn from(text: String) -> Failure {
        Failure {
            code: -1,
            text,
            ended: None,
        }
    }
}

impl From<CtxError> for Failure {
    fn from(err: CtxError) -> Failure {
        let text = err.to_string();
        Failure {
            ended: Some(err),
            ..text.into()
        }
    }
}

impl From<io::Error> for Failure {
    fn from(err: io::Error) -> Failure {
        os_error(&err).into()
    }
}

pub(crate) async fn start(
    ctx: &CancelCtx,
    tool: &Tool<'_>,
    pipes: [Stdio; 3],
) -> Result<Child, Failure> {
    let (name, program) = (tool.program, tool.program.to_string());
    let found = files::outside(move |fs| match program.contains('/') {
        true => Some(program),
        false => launchenv::look_path(fs, &program),
    });
    let Some(program) = found.await else {
        let name = quote(name);
        return Err(format!("exec: {name}: executable file not found in $PATH").into());
    };
    if let Some(err) = ctx.err() {
        return Err(err.into());
    }
    let mut made = command(&program);
    made.arg0(name).args(&tool.args).kill_on_drop(true);
    if let Some(env) = tool.env {
        made.env_clear();
        made.envs(env.iter().filter_map(|entry| entry.split_once('=')));
    } else if let Some(dir) = tool.dir {
        made.env("PWD", filepath::abs(dir)?);
    }
    if let Some(dir) = tool.dir {
        made.current_dir(dir);
    }
    if tool.group {
        made.process_group(0);
    }
    let [stdin, stdout, stderr] = pipes;
    made.stdin(stdin).stdout(stdout).stderr(stderr);
    #[expect(clippy::disallowed_methods, reason = "it limits a process")]
    let limit = ctx.deadline().map_or(NO_LIMIT, |at| at - Instant::now());
    let started = attn_rt::process::spawn(limit, made).await;
    started.map_err(|err| format!("fork/exec {program}: {}", os_error(&err)).into())
}

/// Waits for the process and for what reads its pipes. No answer of the reading means that it did not end within `delay`
/// after the process.
#[expect(clippy::disallowed_methods, reason = "it limits a process")]
pub(crate) async fn finish<R>(
    ctx: &CancelCtx,
    mut child: Child,
    group: bool,
    delay: Option<Duration>,
    reading: impl Future<Output = R>,
) -> (Result<(), Failure>, Option<R>) {
    let mut reading = pin!(reading);
    let mut read = None;
    let mut killed = false;
    let ended = loop {
        tokio::select! {
            biased;
            ended = child.wait() => break ended,
            all = &mut reading, if read.is_none() => read = Some(all),
            _ = ctx.done() => {
                killed = true;
                if group {
                    kill_group(&child);
                    break reap_group(&mut child).await;
                }
                let _ = child.start_kill();
                break child.wait().await;
            }
        }
    };
    if read.is_none() {
        read = match delay {
            None => Some(reading.await),
            Some(delay) => tokio::time::timeout(delay, reading).await.ok(),
        };
    }
    (outcome(&ended, ctx.err().filter(|_| killed)), read)
}

fn outcome(ended: &io::Result<ExitStatus>, killed: Option<CtxError>) -> Result<(), Failure> {
    let exit = exit_of(ended);
    if !exit.error.is_empty() {
        let code = exit.exit_code.unwrap_or(-1);
        let text = exit.error;
        return Err(Failure {
            code,
            text,
            ended: None,
        });
    }
    killed.map_or(Ok(()), |err| Err(err.into()))
}

async fn all(from: Option<impl AsyncRead + Unpin>) -> Vec<u8> {
    let mut read = Vec::new();
    if let Some(mut from) = from {
        let _ = from.read_to_end(&mut read).await;
    }
    read
}

pub(crate) struct Printed {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub ended: Result<(), Failure>,
}

pub(crate) async fn output(ctx: &CancelCtx, tool: &Tool<'_>) -> Printed {
    let pipes = [Stdio::null(), Stdio::piped(), Stdio::piped()];
    let mut child = match start(ctx, tool, pipes).await {
        Ok(child) => child,
        Err(failure) => {
            return Printed {
                stdout: Vec::new(),
                stderr: Vec::new(),
                ended: Err(failure),
            };
        }
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let reading = async { tokio::join!(all(stdout), all(stderr)) };
    let (ended, read) = finish(ctx, child, tool.group, None, reading).await;
    let (stdout, stderr) = read.unwrap_or_default();
    Printed {
        stdout,
        stderr,
        ended,
    }
}

/// Starts a process whose two outputs are one pipe.
pub(crate) async fn start_combined(
    ctx: &CancelCtx,
    tool: &Tool<'_>,
) -> Result<(Child, pipe::Receiver), Failure> {
    let (reader, writer) = std::io::pipe()?;
    let second = writer.try_clone()?;
    let child = start(ctx, tool, [Stdio::null(), writer.into(), second.into()]).await?;
    Ok((child, pipe::Receiver::from_owned_fd(OwnedFd::from(reader))?))
}

/// Go's CombinedOutput.
pub(crate) async fn combined(ctx: &CancelCtx, tool: &Tool<'_>) -> (Vec<u8>, Result<(), Failure>) {
    match start_combined(ctx, tool).await {
        Err(failure) => (Vec::new(), Err(failure)),
        Ok((child, printed)) => {
            let reading = all(Some(printed));
            let (ended, read) = finish(ctx, child, tool.group, None, reading).await;
            (read.unwrap_or_default(), ended)
        }
    }
}
