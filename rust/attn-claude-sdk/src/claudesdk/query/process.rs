use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use attn_rt::{CancelCtx, Lifetime, files, golang, process};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};

use super::Query;
use super::driver::random;
use super::spawn_task;
use crate::claudesdk::*;

// A spawn of the claude on PATH returned in 0.4 ms at the median and 2.5 ms at worst over 50 starts.
const SPAWN_LIMIT: Duration = Duration::from_secs(30);

/// Starts the CLI in a process group of its own, which is killed once the CLI exits, with stdin on a socket.
pub async fn exec(o: SpawnOptions) -> Result<Spawned, Error> {
    let cwd = o.cwd.clone();
    let name = o.command.clone();
    let (cwd_is_missing, command) = files::outside(move |fs| {
        let missing = !cwd.is_empty()
            && fs
                .metadata(&cwd)
                .is_err_and(|e| e.kind() == ErrorKind::NotFound);
        (missing, look_path(fs, &name))
    })
    .await;
    if cwd_is_missing {
        return Err(Error::LaunchFailed { cwd: o.cwd });
    }
    let not_found = || Error::ExecutableNotFound {
        path: o.command.clone(),
    };
    let Some(command) = command? else {
        return Err(not_found());
    };
    let other = |e: io::Error| Error::Other(e.to_string());
    let (theirs, ours) = UnixStream::pair().map_err(other)?;
    let theirs = theirs.into_std().map_err(other)?;
    theirs.set_nonblocking(false).map_err(other)?;
    let mut cli = attn_rt::process::command(command);
    cli.arg0(&o.command)
        .args(&o.args)
        .env_clear()
        .envs(o.env.iter().filter_map(|entry| entry.split_once('=')))
        .stdin(Stdio::from(OwnedFd::from(theirs)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    if !o.cwd.is_empty() {
        cli.current_dir(&o.cwd);
    }
    let mut child = process::spawn(SPAWN_LIMIT, cli)
        .await
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => not_found(),
            _ => other(e),
        })?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(Error::Other(
            "claudesdk: the CLI started without its pipes".into(),
        ));
    };
    let (signal, signals) = mpsc::unbounded_channel();
    Ok(Spawned {
        stdin: Box::new(ours),
        stdout: Box::new(stdout),
        stderr: Box::new(stderr),
        signal: Box::new(move |number| {
            signal
                .send(number)
                .map_err(|_| io::Error::other("os: process already finished"))
        }),
        exit: Box::pin(wait_then_kill_group(child, signals)),
    })
}

/// Go's exec.LookPath: a name without a slash is found on this process's PATH, not on the child's.
fn look_path(fs: &files::Outside, name: &str) -> Result<Option<PathBuf>, Error> {
    if name.contains('/') {
        return Ok(Some(PathBuf::from(name)));
    }
    let Some(path) = std::env::var_os("PATH") else {
        return Ok(None);
    };
    let found = std::env::split_paths(&path)
        .map(|dir| {
            if dir.as_os_str().is_empty() {
                Path::new(".").join(name)
            } else {
                dir.join(name)
            }
        })
        .find(|candidate| {
            use std::os::unix::fs::PermissionsExt;
            fs.metadata(candidate)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        });
    if found.as_ref().is_some_and(|found| found.is_relative()) {
        return Err(Error::Other(format!(
            "exec: {}: cannot run executable found relative to current directory",
            golang::quote(name)
        )));
    }
    Ok(found)
}

/// The one owner of the child: a signal reaches it only before it is reaped, so never a process that took its pid.
async fn wait_then_kill_group(mut child: Child, mut signals: mpsc::UnboundedReceiver<i32>) -> Exit {
    let status = loop {
        tokio::select! {
            status = process::reap_group(&mut child) => break status,
            Some(number) = signals.recv() => {
                if let Some(pid) = child.id() {
                    kill(pid as i32, number);
                }
            }
        }
    };
    status.map(exit_of).unwrap_or_default()
}

fn kill(pid: i32, signal: i32) {
    // SAFETY: kill takes no pointers.
    unsafe {
        libc::kill(pid, signal);
    }
}

fn exit_of(status: ExitStatus) -> Exit {
    match status.signal() {
        Some(signal) => Exit {
            code: None,
            signal: signal_name(signal),
        },
        None => Exit {
            code: status.code().map(i64::from),
            signal: String::new(),
        },
    }
}

fn signal_name(signal: i32) -> String {
    let name = match signal {
        libc::SIGTERM => "SIGTERM",
        libc::SIGKILL => "SIGKILL",
        libc::SIGINT => "SIGINT",
        libc::SIGHUP => "SIGHUP",
        libc::SIGQUIT => "quit",
        libc::SIGILL => "illegal instruction",
        #[cfg(target_os = "linux")]
        libc::SIGTRAP => "trace/breakpoint trap",
        #[cfg(target_os = "macos")]
        libc::SIGTRAP => "trace/BPT trap",
        #[cfg(target_os = "linux")]
        libc::SIGABRT => "aborted",
        #[cfg(target_os = "macos")]
        libc::SIGABRT => "abort trap",
        libc::SIGBUS => "bus error",
        libc::SIGFPE => "floating point exception",
        libc::SIGUSR1 => "user defined signal 1",
        libc::SIGSEGV => "segmentation fault",
        libc::SIGUSR2 => "user defined signal 2",
        libc::SIGPIPE => "broken pipe",
        libc::SIGALRM => "alarm clock",
        libc::SIGSYS => "bad system call",
        libc::SIGVTALRM => "virtual timer expired",
        libc::SIGPROF => "profiling timer expired",
        #[cfg(target_os = "linux")]
        libc::SIGXCPU => "CPU time limit exceeded",
        #[cfg(target_os = "linux")]
        libc::SIGXFSZ => "file size limit exceeded",
        #[cfg(target_os = "linux")]
        libc::SIGSTKFLT => "stack fault",
        #[cfg(target_os = "linux")]
        libc::SIGPWR => "power failure",
        #[cfg(target_os = "linux")]
        libc::SIGIO => "I/O possible",
        #[cfg(target_os = "macos")]
        libc::SIGXCPU => "cputime limit exceeded",
        #[cfg(target_os = "macos")]
        libc::SIGXFSZ => "filesize limit exceeded",
        #[cfg(target_os = "macos")]
        libc::SIGEMT => "EMT trap",
        other => return format!("signal {other}"),
    };
    name.to_string()
}

enum Feed {
    Line(Vec<u8>),
    Close,
}

/// Writes stdin lines in order on a task of its own, so a CLI that stops reading never blocks a step.
pub(super) struct LineWriter {
    lines: mpsc::UnboundedSender<Feed>,
    abandoned: CancelCtx,
    closed: CancelCtx,
}

impl LineWriter {
    fn new(life: &Lifetime, mut stdin: Box<dyn AsyncWrite + Send + Unpin>) -> LineWriter {
        let (lines, mut queued) = mpsc::unbounded_channel();
        let writer = LineWriter {
            lines,
            abandoned: CancelCtx::background(),
            closed: CancelCtx::background(),
        };
        let (abandoned, closed) = (writer.abandoned.clone(), writer.closed.clone());
        spawn_task(life, "claude sdk stdin", async move {
            let written = async {
                while let Some(feed) = queued.recv().await {
                    match feed {
                        Feed::Line(line) => {
                            let _ = stdin.write_all(&line).await;
                        }
                        Feed::Close => {
                            let _ = stdin.shutdown().await;
                            break;
                        }
                    }
                }
            };
            let _ = abandoned.wait(written).await;
            drop(stdin);
            closed.cancel();
        });
        writer
    }

    pub(super) fn write(&self, mut line: String) {
        line.push('\n');
        let _ = self.lines.send(Feed::Line(line.into_bytes()));
    }

    /// Ends stdin once every queued line is written.
    pub(super) fn close(&self) {
        let _ = self.lines.send(Feed::Close);
    }

    /// Stops the writer once the CLI is gone.
    fn abandon(&self) {
        self.abandoned.cancel();
    }

    pub(super) async fn closed(&self) {
        self.closed.done().await;
    }
}

pub(super) struct Running {
    pub(super) stdin: LineWriter,
    signal: Box<dyn Fn(i32) -> io::Result<()> + Send + Sync>,
}

pub(super) struct Output {
    stdout: Box<dyn AsyncRead + Send + Unpin>,
    stderr: Box<dyn AsyncRead + Send + Unpin>,
    exit: CallbackFuture<Exit>,
}

impl Running {
    pub(super) fn new(life: &Lifetime, spawned: Spawned) -> (Running, Output) {
        let running = Running {
            stdin: LineWriter::new(life, spawned.stdin),
            signal: spawned.signal,
        };
        let output = Output {
            stdout: spawned.stdout,
            stderr: spawned.stderr,
            exit: spawned.exit,
        };
        (running, output)
    }

    pub(super) fn signal(&self, number: i32) {
        let _ = (self.signal)(number);
    }
}

#[derive(Default)]
struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        let mut start = 0;
        while start < self.pending.len() {
            match std::str::from_utf8(&self.pending[start..]) {
                Ok(valid) => {
                    out.push_str(valid);
                    start = self.pending.len();
                }
                Err(err) => {
                    let valid_len = err.valid_up_to();
                    if valid_len > 0 {
                        out.push_str(
                            std::str::from_utf8(&self.pending[start..start + valid_len])
                                .unwrap_or_default(),
                        );
                        start += valid_len;
                    }
                    match err.error_len() {
                        Some(bad_len) => {
                            out.push('\u{FFFD}');
                            start += bad_len;
                        }
                        None => break,
                    }
                }
            }
        }
        self.pending.drain(..start);
        out
    }

    fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let rest = std::mem::take(&mut self.pending);
        String::from_utf8_lossy(&rest).into_owned()
    }
}

#[derive(Default)]
struct StderrTail {
    raw: String,
}

impl StderrTail {
    fn push(&mut self, chunk: &str) {
        self.raw.push_str(chunk);
        if self.raw.len() > 2 * STDERR_TAIL_LIMIT {
            let cut = tail_start(&self.raw, STDERR_TAIL_LIMIT);
            self.raw.drain(..cut);
        }
    }

    fn shown(&self) -> String {
        let mut filtered = String::with_capacity(self.raw.len());
        for segment in self.raw.split_inclusive('\n') {
            if segment.starts_with("cli_exit_cause=") {
                continue;
            }
            filtered.push_str(segment);
        }
        let start = tail_start(&filtered, STDERR_TAIL_LIMIT);
        filtered[start..].trim().to_string()
    }
}

fn tail_start(text: &str, max_bytes: usize) -> usize {
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    start
}

/// Steps every stdout line, then the exit once stdout ended and stderr drained or hit STDERR_DRAIN. A final stdout
/// line with no newline is dropped, as the SDK drops it.
pub(super) async fn read_process(q: Query, output: Output, parking: Option<ParkingFolder>) {
    let Output {
        stdout,
        mut stderr,
        exit,
    } = output;
    let lines = async {
        let mut stdout = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            line.clear();
            match stdout.read_until(b'\n', &mut line).await {
                Ok(_) if line.ends_with(b"\n") => {
                    line.pop();
                    q.step(Event::Line {
                        at: q.now(),
                        text: line.clone(),
                    });
                }
                _ => return,
            }
        }
    };
    let (cb_tx, cb_done) = match q.inner.options.stderr.clone() {
        Some(callback) => {
            let (tx, mut rx) = mpsc::unbounded_channel::<String>();
            let (done_tx, done_rx) = oneshot::channel::<()>();
            spawn_task(&q.inner.life, "claude sdk stderr", async move {
                while let Some(chunk) = rx.recv().await {
                    callback(&chunk);
                }
                let _ = done_tx.send(());
            });
            (Some(tx), Some(done_rx))
        }
        None => (None, None),
    };
    let mut tail = StderrTail::default();
    let exit = {
        let cb_tx = cb_tx;
        let read_stderr = async {
            let mut decoder = Utf8Stream::default();
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) | Err(_) => {
                        let rest = decoder.finish();
                        if !rest.is_empty() {
                            tail.push(&rest);
                            if let Some(tx) = &cb_tx {
                                let _ = tx.send(rest);
                            }
                        }
                        break;
                    }
                    Ok(n) => {
                        let chunk = decoder.push(&buf[..n]);
                        if !chunk.is_empty() {
                            tail.push(&chunk);
                            if let Some(tx) = &cb_tx {
                                let _ = tx.send(chunk);
                            }
                        }
                    }
                }
            }
        };
        tokio::pin!(read_stderr);
        let mut stderr_done = false;
        let lines_and_exit = async { tokio::join!(lines, exit) };
        tokio::pin!(lines_and_exit);
        let ((), exit) = loop {
            tokio::select! {
                biased;
                res = &mut lines_and_exit => break res,
                () = &mut read_stderr, if !stderr_done => {
                    stderr_done = true;
                }
            }
        };
        if !stderr_done {
            tokio::select! {
                biased;
                () = &mut read_stderr => {}
                () = attn_rt::realtime::io_sleep(STDERR_DRAIN) => {}
            }
        }
        exit
    };
    if let Some(done) = cb_done {
        tokio::select! {
            biased;
            _ = done => {}
            () = attn_rt::realtime::io_sleep(STDERR_DRAIN) => {}
        }
    }
    if let Some(process) = &q.inner.process {
        process.stdin.abandon();
    }
    if let Some(folder) = parking {
        folder.remove().await;
    }
    q.inner.gone.cancel();
    q.step(Event::Exited(Exited {
        at: q.now(),
        code: exit.code,
        signal: exit.signal,
        stderr: tail.shown(),
    }));
}

/// The folder prewarm() parks a spare in: spare- and 6 letters or digits, under the CLI's config home
/// (lifecycle/spare-model-call spawned in spares/spare-B6MDVO). Dropping it removes it.
pub(super) struct ParkingFolder(Option<String>);

impl ParkingFolder {
    pub(super) fn path(&self) -> &str {
        self.0.as_deref().unwrap_or_default()
    }

    async fn remove(mut self) {
        if let Some(path) = self.0.take() {
            let _ = files::run(move |fs| fs.remove_dir_all(path)).await;
        }
    }
}

impl Drop for ParkingFolder {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            #[expect(
                clippy::disallowed_methods,
                reason = "Drop cleans up the temp parking folder synchronously"
            )]
            let _ = files::here(|fs| fs.remove_dir_all(path));
        }
    }
}

const PARKING_NAME: &str = "spare-";

const PARKING_LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

pub(super) async fn make_parking_folder(env: Vec<String>) -> Result<ParkingFolder, Error> {
    files::run(move |fs| {
        let spares = config_home(&env).join("spares");
        let other = |e: io::Error| Error::Other(e.to_string());
        fs.create_dir_all(&spares, 0o700).map_err(other)?;
        loop {
            let mut pick = random();
            let name: String = (0..6)
                .map(|_| {
                    let letters = PARKING_LETTERS.len() as u64;
                    let letter = PARKING_LETTERS[(pick % letters) as usize];
                    pick /= letters;
                    letter as char
                })
                .collect();
            let dir = spares.join(format!("{PARKING_NAME}{name}"));
            match fs.create_dir(&dir, 0o700) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(other(e)),
                Ok(()) => return Ok(ParkingFolder(Some(dir.to_string_lossy().into_owned()))),
            }
        }
    })
    .await
}

fn config_home(env: &[String]) -> PathBuf {
    let mut home = "";
    for entry in env {
        match entry.split_once('=') {
            Some(("CLAUDE_CONFIG_DIR", value)) if !value.is_empty() => return value.into(),
            Some(("HOME", value)) => home = value,
            _ => {}
        }
    }
    Path::new(home).join(".claude")
}
