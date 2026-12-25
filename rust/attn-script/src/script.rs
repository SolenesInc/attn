use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use attn_rt::{CancelCtx, golang, process};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Child;

pub const COMMAND: &str = "_run-script";

pub type Search = Box<dyn FnMut(&str) -> Answer + Send + Sync>;

#[derive(Serialize, Deserialize)]
pub struct Job {
    pub source: String,
    pub functions: Vec<String>,
    pub limits: Limits,
    #[serde(skip)]
    pub search: Option<Search>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Limits {
    pub memory: usize,
    pub stack: usize,
    #[serde(with = "nanoseconds")]
    pub compute: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            memory: 64 << 20, // Parsing a 211 KB result leaves the child at 28 to 31 MB; an endless allocation ended at 90 to 99 MB.
            stack: 512 << 10,
            compute: Duration::from_secs(2), // 1,000 commands took 0.04 to 0.08 s of CPU, and 192 reads of a 211 KB result 0.5 to 1.3 s.
        }
    }
}

mod nanoseconds {
    use super::*;

    pub fn serialize<S: serde::Serializer>(d: &Duration, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_u64(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Duration, D::Error> {
        u64::deserialize(from).map(Duration::from_nanos)
    }
}

pub const RESULT_TEXT: usize = 55_000; // attn's tools tell Claude Code 2.1.337 they answer up to this, past the 50,000 it would otherwise save to a file. It also cuts a result past 25,000 tokens: the guide's densest text, the script page's Luau, took 8,831 tokens for 20,000 characters, so 55,000 such characters are 24,230. The script page with one more page is 51,047.
pub(crate) const FAILED_TEXT: usize = 20_000; // The daemon's result cuts an error at 25,000; the longest command's rules, which a refusal carries, take 2,900.
pub const ARGUMENTS: usize = 8 << 20; // All calls of one script. Of 1,000 seeds the longest body is 113 KB and the largest plot's bodies together 430 KB; a seed's body may be 1 MB.

const FROM_CHILD: usize = ARGUMENTS + (2 << 20); // Beside its calls a run sends its logs, returned text and error, cut to at most 1.4 MB at 6 bytes a character.

const START_LIMIT: Duration = Duration::from_secs(60); // Go has none. The daemon ends a script's call after 52 s, so its context always ends first.

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub json: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<Refusal>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Refusal {
    #[serde(deserialize_with = "null_is_empty")]
    pub code: String,
    #[serde(deserialize_with = "null_is_empty")]
    pub message: String,
    #[serde(deserialize_with = "null_is_empty")]
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fix: String,
    #[serde(deserialize_with = "null_is_empty")]
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
}

fn null_is_empty<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub returned: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub has: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logs: Vec<String>,
    #[serde(skip_serializing_if = "is_zero")]
    pub dropped: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub failed: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub line: usize,
}

impl Output {
    pub(crate) fn failed(failed: impl Into<String>) -> Output {
        Output {
            failed: failed.into(),
            ..Output::default()
        }
    }
}

fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Message {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<Job>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call: Option<Call>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "null_is_json")]
    pub search: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<Output>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Call {
    pub name: String,
    pub args: Box<RawValue>,
}

fn null_is_json<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::deserialize(from).map(Some)
}

pub(crate) fn encode_line(message: &Message) -> Vec<u8> {
    let mut line = serde_json::to_vec(message).unwrap_or_default();
    line.push(b'\n');
    line
}

pub(crate) fn decode_line(line: &[u8]) -> serde_json::Result<Message> {
    serde_json::from_str(&golang::tolerant_json(line))
}

/// Runs the job in a child of this executable, which must call [`crate::serve`] when its first argument is [`COMMAND`].
/// A host's answer is awaited to its end, also after the context has ended.
pub async fn run<Answering: Future<Output = Answer>>(
    ctx: &CancelCtx,
    job: Job,
    host: impl FnMut(String, String) -> Answering,
) -> Output {
    match run_child(ctx, job, host).await {
        Ok(out) => out,
        Err(failed) => Output::failed(match ctx.err() {
            Some(cause) => format!("the script was stopped before it ended: {cause}"),
            None => failed,
        }),
    }
}

async fn run_child<Answering: Future<Output = Answer>>(
    ctx: &CancelCtx,
    job: Job,
    host: impl FnMut(String, String) -> Answering,
) -> Result<Output, String> {
    let not_started =
        |err: &dyn std::fmt::Display| format!("the script's runner did not start: {err}");
    let mut command = process::command(executable().map_err(|err| not_started(&err))?);
    command
        .arg(COMMAND)
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let started = ctx.wait(process::spawn(START_LIMIT, command)).await;
    let mut child = started
        .map_err(|err| not_started(&err))?
        .map_err(|err| not_started(&err))?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(not_started(&"it has no pipes"));
    };

    let talk = async {
        let conversed = converse(ctx, job, host, &mut child, &mut stdin, stdout).await;
        drop(stdin);
        if matches!(conversed, Err(Broken::Said(_) | Broken::Stopped)) {
            let _ = child.start_kill();
        }
        let exit = match ctx.wait(child.wait()).await {
            Ok(exit) => exit,
            Err(_) => {
                let _ = child.start_kill();
                child.wait().await
            }
        };
        (conversed, exit)
    };
    let ((conversed, exit), crash) = tokio::join!(talk, first_line(stderr));
    conversed.map_err(|broken| match broken {
        Broken::Said(failed) => failed,
        Broken::Stopped => "the script was stopped".into(),
        Broken::Gone => {
            let exit = exit.map_or_else(|err| err.to_string(), exit_text);
            format!("the script's runner died before the script ended: {exit}{crash}")
        }
    })
}

fn executable() -> std::io::Result<PathBuf> {
    let path = std::env::current_exe()?;
    let kept = path
        .to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"));
    Ok(kept.map(PathBuf::from).unwrap_or(path))
}

enum Broken {
    Gone,
    Stopped,
    Said(String),
}

async fn converse<Answering: Future<Output = Answer>>(
    ctx: &CancelCtx,
    mut job: Job,
    mut host: impl FnMut(String, String) -> Answering,
    child: &mut Child,
    stdin: &mut (impl AsyncWrite + Unpin),
    stdout: impl AsyncRead + Unpin,
) -> Result<Output, Broken> {
    let mut search = job.search.take();
    let functions = job.functions.clone();
    let first = Message {
        job: Some(job),
        ..Message::default()
    };
    send(ctx, stdin, &first).await?;
    let mut pipe = BufReader::new(stdout.take(FROM_CHILD as u64));
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = ctx.wait(pipe.read_until(b'\n', &mut line)).await;
        read.map_err(|_| Broken::Stopped)?
            .map_err(|err| broken_message(&err))?;
        if line.last() != Some(&b'\n') {
            return Err(match pipe.get_ref().limit() {
                0 => Broken::Said(format!(
                    "the script stopped: its runner sent more than {}",
                    size(FROM_CHILD)
                )),
                _ => Broken::Gone,
            });
        }
        let message = decode_line(&line).map_err(|err| broken_message(&err))?;
        let answer = if let Some(done) = message.done {
            return Ok(done);
        } else if let Some(Call { name, args }) = message.call {
            match refused_call(&functions, &name, args.get()) {
                Some(refusal) => refused(refusal),
                None => answered(ctx, child, host(name, args.get().to_string())).await,
            }
        } else if let Some(args) = message.search {
            answer_search(search.as_mut(), args.get())
        } else {
            return Err(Broken::Said(
                "the script's runner sent a message that is neither a call nor done".into(),
            ));
        };
        let answer = Message {
            answer: Some(answer),
            ..Message::default()
        };
        send(ctx, stdin, &answer).await?;
    }
}

async fn answered(
    ctx: &CancelCtx,
    child: &mut Child,
    answering: impl Future<Output = Answer>,
) -> Answer {
    let mut answering = std::pin::pin!(answering);
    if let Ok(answer) = ctx.wait(&mut answering).await {
        return answer;
    }
    let _ = child.start_kill();
    answering.await
}

fn broken_message(err: &dyn std::fmt::Display) -> Broken {
    Broken::Said(format!("the script's runner sent a broken message: {err}"))
}

async fn send(
    ctx: &CancelCtx,
    stdin: &mut (impl AsyncWrite + Unpin),
    message: &Message,
) -> Result<(), Broken> {
    let line = encode_line(message);
    match ctx.wait(stdin.write_all(&line)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(Broken::Gone),
        Err(_) => Err(Broken::Stopped),
    }
}

fn refused(refusal: Refusal) -> Answer {
    Answer {
        refusal: Some(refusal),
        ..Answer::default()
    }
}

fn refused_call(functions: &[String], name: &str, args: &str) -> Option<Refusal> {
    if !functions.iter().any(|offered| offered == name) {
        return Some(Refusal {
            code: "no_such_command".into(),
            message: "this script may not call that command".into(),
            ..Refusal::default()
        });
    }
    (!args.trim_start().starts_with('{')).then(|| Refusal {
        code: "usage".into(),
        message: format!("{name} takes one object of named arguments"),
        command: name.into(),
        ..Refusal::default()
    })
}

fn answer_search(search: Option<&mut Search>, args: &str) -> Answer {
    let refused = |code: &str, message: &str| {
        refused(Refusal {
            code: code.into(),
            message: message.into(),
            command: "search".into(),
            ..Refusal::default()
        })
    };
    match search {
        None => refused("no_such_command", "this script may not call search"),
        Some(_) if !args.trim_start().starts_with('{') => {
            refused("usage", "search takes a query string or one options object")
        }
        Some(search) => search(args),
    }
}

const FIRST_LINE_KEPT: usize = 4096; // a crash names its signal in the first 100 bytes of stderr

async fn first_line(mut stderr: impl AsyncRead + Unpin) -> String {
    let (mut kept, mut part) = (Vec::new(), [0; FIRST_LINE_KEPT]);
    while let Ok(read @ 1..) = stderr.read(&mut part).await {
        kept.extend_from_slice(&part[..read.min(FIRST_LINE_KEPT - kept.len())]);
    }
    let kept = golang::tolerant_text(&kept);
    match kept.trim().lines().next() {
        Some(line) => format!(": {line}"),
        None => String::new(),
    }
}

fn exit_text(exit: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    let dumped = if exit.core_dumped() {
        " (core dumped)"
    } else {
        ""
    };
    match (exit.signal(), exit.code()) {
        (Some(signal), _) => format!("signal: {}{dumped}", signal_name(signal)),
        (None, Some(0) | None) => "<nil>".into(),
        (None, Some(code)) => format!("exit status {code}"),
    }
}

fn signal_name(signal: i32) -> String {
    let mac = cfg!(target_os = "macos");
    let name = match signal {
        libc::SIGHUP => "hangup",
        libc::SIGINT => "interrupt",
        libc::SIGQUIT => "quit",
        libc::SIGILL => "illegal instruction",
        libc::SIGTRAP if mac => "trace/BPT trap",
        libc::SIGTRAP => "trace/breakpoint trap",
        libc::SIGABRT if mac => "abort trap",
        libc::SIGABRT => "aborted",
        libc::SIGBUS => "bus error",
        libc::SIGFPE => "floating point exception",
        libc::SIGKILL => "killed",
        libc::SIGSEGV => "segmentation fault",
        libc::SIGPIPE => "broken pipe",
        libc::SIGTERM => "terminated",
        libc::SIGXCPU if mac => "cputime limit exceeded",
        libc::SIGXCPU => "CPU time limit exceeded",
        libc::SIGSYS => "bad system call",
        _ => return format!("signal {signal}"),
    };
    name.into()
}

pub(crate) fn size(bytes: usize) -> String {
    if bytes.is_multiple_of(1 << 20) {
        format!("{} MB", bytes >> 20)
    } else {
        format!("{} KB", bytes >> 10)
    }
}
