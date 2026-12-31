//! Go's os/exec, as the converted packages use it: no process group. A context that ends kills the process itself, and the
//! call returns once every holder of its pipes has let go, or [PIPES_HELD_LIMIT] after the process ended.

use std::ffi::{CString, OsStr, OsString};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs, Outside};
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use bstr::BString;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::pipe;
use tokio::process::ChildStdout;
use tokio::sync::Notify;

use crate::error::{Cause, Error, ExitError};

pub type Stdout = BufReader<ChildStdout>;

/// Reads what the process prints while it runs. True means enough: the process is killed, and that is no error.
pub trait Reader: Send {
    fn read<'a>(&'a mut self, stdout: &'a mut Stdout) -> BoxFutureOf<'a, bool>;
}

pub type BoxFutureOf<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub enum Answer<'a> {
    /// Go's Output: the error output goes into the error, cut in the middle when it is long.
    Stdout,
    /// Go's CombinedOutput: both in one, in the order they were written.
    Combined,
    Read(&'a mut dyn Reader),
}

pub struct Process<'a> {
    pub program: &'a str,
    pub args: Vec<BString>,
    pub dir: Option<&'a str>,
    /// None inherits the environment, and sets PWD to the folder as Go does.
    pub env: Option<Vec<(OsString, OsString)>>,
    pub stdin: Option<Vec<u8>>,
    pub answer: Answer<'a>,
}

/// The context ends a start that takes too long. A year is past every start that ends.
const NO_LIMIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// How long the pipes may stay open once the process has ended. After 265 calls of git that ended by themselves they closed
/// within 0.72 ms. After 120 kills of clone, fetch and worktree add, what git had started closed them within 4.7 s, on a
/// machine with a load of 46.
const PIPES_HELD_LIMIT: Duration = Duration::from_secs(30);

/// Go's prefixSuffixSaver in os/exec: how much of each end of the error output it keeps.
const STDERR_KEPT: usize = 32 << 10;

pub async fn run(
    ctx: &CancelCtx,
    stop: &(dyn Fn() + Sync),
    process: Process<'_>,
) -> (Vec<u8>, Option<Error>) {
    let mut out = Vec::new();
    let failure = run_into(ctx, stop, process, &mut out).await.err();
    (out, failure)
}

async fn run_into(
    ctx: &CancelCtx,
    stop: &(dyn Fn() + Sync),
    process: Process<'_>,
    out: &mut Vec<u8>,
) -> Result<(), Error> {
    let program = process.program.to_string();
    let resolved = files::outside(move |fs| look_path(fs, &program)).await?;
    if let Some(err) = ctx.err() {
        return Err(Error::ended(err));
    }
    let mut command = attn_rt::process::command(&resolved);
    command.arg0(process.program);
    command.args(process.args.iter().map(|arg| OsStr::from_bytes(arg)));
    command.kill_on_drop(true);
    match (&process.env, process.dir) {
        (Some(env), _) => {
            command.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
        }
        (None, Some(dir)) => {
            if let Ok(dir) = filepath::abs(dir) {
                command.env("PWD", dir);
            }
        }
        (None, None) => {}
    }
    if let Some(dir) = process.dir {
        command.current_dir(dir);
    }
    command.stdin(match process.stdin {
        Some(_) => Stdio::piped(),
        None => Stdio::null(),
    });
    let mut both = None;
    if matches!(process.answer, Answer::Combined) {
        let (reader, writer) = std::io::pipe().map_err(|err| Error::new(os_error(&err)))?;
        let second = writer
            .try_clone()
            .map_err(|err| Error::new(os_error(&err)))?;
        command.stdout(writer).stderr(second);
        let reader = pipe::Receiver::from_owned_fd(OwnedFd::from(reader));
        both = Some(reader.map_err(|err| Error::new(os_error(&err)))?);
    } else {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let started = tokio::select! {
        started = attn_rt::process::spawn(NO_LIMIT, command) => started,
        _ = ctx.done() => return Err(killed_as_it_started()),
    };
    let mut child = match started {
        Ok(child) => child,
        Err(err) => return Err(not_started(process.dir, resolved, err).await),
    };

    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let feed = async {
        let (Some(mut pipe), Some(input)) = (stdin, process.stdin) else {
            return Ok(());
        };
        match pipe.write_all(&input).await {
            Err(err) if err.kind() != std::io::ErrorKind::BrokenPipe => Err(err),
            _ => Ok(()),
        }
    };
    let reads = matches!(process.answer, Answer::Read(_));
    let answer = async {
        match process.answer {
            Answer::Stdout => all(stdout, out).await.map(|()| false),
            Answer::Combined => all(both, out).await.map(|()| false),
            Answer::Read(reader) => {
                let Some(stdout) = stdout else {
                    return Ok(false);
                };
                let mut stdout = BufReader::new(stdout);
                let enough = reader.read(&mut stdout).await;
                if enough {
                    stop();
                } else {
                    let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
                }
                Ok(enough)
            }
        }
    };
    let mut printed = Vec::new();
    let read = Notify::new();
    let talk = async {
        let talked = tokio::join!(feed, answer, all(stderr, &mut printed));
        read.notify_one();
        talked
    };
    /// False for a process that has ended already, whose answer counts.
    fn kill(child: &mut tokio::process::Child) -> bool {
        matches!(child.try_wait(), Ok(None)) && child.start_kill().is_ok()
    }
    let ending = async {
        let ended = async {
            if reads {
                read.notified().await;
            }
            child.wait().await
        };
        let ended = tokio::select! {
            biased;
            status = ended => Some(status),
            _ = ctx.done() => None,
        };
        match ended {
            Some(status) => (status, false),
            None => {
                let killed = kill(&mut child);
                (child.wait().await, killed)
            }
        }
    };
    let ((status, killed), talked) =
        attn_rt::process::drained(PIPES_HELD_LIMIT, ending, talk).await;
    let status = status.map_err(|err| Error::new(os_error(&err)))?;
    let (fed, answered, errors) = talked.unwrap_or((Ok(()), Ok(false), Ok(())));
    if matches!(answered, Ok(true)) {
        return Ok(());
    }
    if !status.success() {
        return Err(exit_error(
            status,
            if reads { printed } else { cut_middle(printed) },
        ));
    }
    if let (true, Some(err)) = (killed, ctx.err()) {
        return Err(Error::ended(err));
    }
    fed.and(answered.map(|_| ()))
        .and(errors)
        .map_err(|err| Error::new(os_error(&err)))
}

async fn all(pipe: Option<impl AsyncRead + Unpin>, out: &mut Vec<u8>) -> std::io::Result<()> {
    if let Some(mut pipe) = pipe {
        pipe.read_to_end(out).await?;
    }
    Ok(())
}

fn cut_middle(printed: Vec<u8>) -> Vec<u8> {
    if printed.len() <= 2 * STDERR_KEPT {
        return printed;
    }
    let left_out = printed.len() - 2 * STDERR_KEPT;
    let note = format!("\n... omitting {left_out} bytes ...\n");
    [
        &printed[..STDERR_KEPT],
        note.as_bytes(),
        &printed[printed.len() - STDERR_KEPT..],
    ]
    .concat()
}

fn exit_error(status: ExitStatus, stderr: Vec<u8>) -> Error {
    let text = match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit status {code}"),
        (None, signal) => {
            let dumped = if status.core_dumped() {
                " (core dumped)"
            } else {
                ""
            };
            format!(
                "signal: {}{dumped}",
                signal_text(signal.unwrap_or_default())
            )
        }
    };
    let exit = ExitError {
        code: status.code().unwrap_or(-1),
        text: text.clone(),
        stderr,
    };
    Error::caused(text, Cause::Exit(exit))
}

fn killed_as_it_started() -> Error {
    exit_error(ExitStatus::from_raw(libc::SIGKILL), Vec::new())
}

/// What Go calls each signal, from 1 on.
#[cfg(target_os = "linux")]
const SIGNALS: [&str; 31] = [
    "hangup",
    "interrupt",
    "quit",
    "illegal instruction",
    "trace/breakpoint trap",
    "aborted",
    "bus error",
    "floating point exception",
    "killed",
    "user defined signal 1",
    "segmentation fault",
    "user defined signal 2",
    "broken pipe",
    "alarm clock",
    "terminated",
    "stack fault",
    "child exited",
    "continued",
    "stopped (signal)",
    "stopped",
    "stopped (tty input)",
    "stopped (tty output)",
    "urgent I/O condition",
    "CPU time limit exceeded",
    "file size limit exceeded",
    "virtual timer expired",
    "profiling timer expired",
    "window changed",
    "I/O possible",
    "power failure",
    "bad system call",
];

/// What Go calls each signal, from 1 on.
#[cfg(target_os = "macos")]
const SIGNALS: [&str; 31] = [
    "hangup",
    "interrupt",
    "quit",
    "illegal instruction",
    "trace/BPT trap",
    "abort trap",
    "EMT trap",
    "floating point exception",
    "killed",
    "bus error",
    "segmentation fault",
    "bad system call",
    "broken pipe",
    "alarm clock",
    "terminated",
    "urgent I/O condition",
    "suspended (signal)",
    "suspended",
    "continued",
    "child exited",
    "stopped (tty input)",
    "stopped (tty output)",
    "I/O possible",
    "cputime limit exceeded",
    "filesize limit exceeded",
    "virtual timer expired",
    "profiling timer expired",
    "window size changes",
    "information request",
    "user defined signal 1",
    "user defined signal 2",
];

fn signal_text(signal: i32) -> String {
    let known = usize::try_from(signal - 1)
        .ok()
        .and_then(|at| SIGNALS.get(at));
    known.map_or_else(|| format!("signal {signal}"), |name| (*name).into())
}

/// Go's exec.LookPath. A program is never taken from the folder it would run in.
fn look_path(fs: &Outside, program: &str) -> Result<PathBuf, Error> {
    if program.contains('/') {
        return Ok(program.into());
    }
    let refused = |why: &str| {
        let program = attn_rt::golang::quote(program);
        Error::new(format!("exec: {program}: {why}"))
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let found = dir.join(program);
        if !executable(fs, &found) {
            continue;
        }
        if !found.is_absolute() {
            return Err(refused(
                "cannot run executable found relative to current directory",
            ));
        }
        return Ok(found);
    }
    let missing = refused("executable file not found in $PATH").to_string();
    Err(Error::caused(missing, Cause::ProgramMissing))
}

fn executable(fs: &Fs, path: &Path) -> bool {
    if fs.metadata(path).map_or(true, |info| info.is_dir()) {
        return false;
    }
    CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| {
        let (at, how) = (libc::AT_FDCWD, libc::AT_EACCESS);
        unsafe { libc::faccessat(at, path.as_ptr(), libc::X_OK, how) == 0 }
    })
}

/// The system gives one error for a folder and for a program that are not there. Go names the one it is. macOS 15 also
/// says that a folder is not there when it is a file or closed, so the folder itself is asked.
async fn not_started(dir: Option<&str>, program: PathBuf, err: std::io::Error) -> Error {
    let text = os_error(&err);
    let program = program.to_string_lossy().into_owned();
    let Some(dir) = dir.map(str::to_string) else {
        return Error::new(format!("fork/exec {program}: {text}"));
    };
    files::outside(move |fs| match fs.metadata(&dir) {
        Err(err) => {
            let cause = match err.kind() {
                std::io::ErrorKind::NotFound => Cause::MissingDirectory,
                kind => Cause::File(kind),
            };
            Error::caused(format!("chdir {dir}: {}", os_error(&err)), cause)
        }
        Ok(_) => {
            let entered = fs.metadata(Path::new(&dir).join("."));
            let text = entered.map_or_else(|err| os_error(&err), |_| text);
            Error::new(format!("fork/exec {program}: {text}"))
        }
    })
    .await
}
