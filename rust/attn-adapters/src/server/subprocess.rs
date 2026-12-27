use std::pin::pin;
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::Host;
use attn_harness::headless::PIPE_DRAIN_LIMIT;
use attn_machine::supervise::{START_DEADLINE, exit_of};
use attn_rt::{CancelCtx, CtxError, golang, process};
use parking_lot::Mutex;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStderr};
use tokio::sync::{mpsc, oneshot};

const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// attn stops, and starts no process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopping;

impl std::fmt::Display for Stopping {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("server: stopping")
    }
}

impl std::error::Error for Stopping {}

/// The last bytes that a program wrote. A limit of zero keeps them all.
#[derive(Clone, Default)]
pub struct TailBuffer(Arc<Mutex<Vec<u8>>>, usize);

impl TailBuffer {
    pub fn new(limit: usize) -> TailBuffer {
        TailBuffer(Arc::default(), limit)
    }

    fn write(&self, bytes: &[u8]) {
        let mut kept = self.0.lock();
        kept.extend_from_slice(bytes);
        let over = kept.len().saturating_sub(self.1);
        if self.1 > 0 && over > 0 {
            kept.drain(..over);
        }
    }

    pub fn text(&self) -> String {
        golang::tolerant_text(&self.0.lock()).into_owned()
    }

    async fn read_from(&self, pipe: Option<ChildStderr>) {
        let Some(mut pipe) = pipe else { return };
        let mut chunk = vec![0; 4 << 10];
        while let Ok(count @ 1..) = pipe.read(&mut chunk).await {
            self.write(&chunk[..count]);
        }
    }
}

/// A program that runs until it answered once. The last error is that of the last poll, or that the time is up.
pub trait Subprocess: Send {
    /// Takes what it needs of the process, such as its input.
    fn started(&mut self, _process: &mut Child) {}

    /// Whether the program answered, or why not, if that is known.
    fn poll(&mut self, ctx: &CancelCtx) -> impl Future<Output = Result<(), Option<Error>>> + Send;

    /// Asks the program to end in a way of its own. False leaves it to a SIGTERM.
    fn stop(&mut self) -> bool {
        false
    }

    /// The program ended before it answered, with `waited` as Go prints its end.
    fn exited(&mut self, waited: &str) -> Error;

    fn timed_out(&mut self, last: Error) -> Error;

    /// The program answered, and then ended with a failure.
    fn stop_failed(&mut self, _waited: &str) -> Result<(), Error> {
        Ok(())
    }

    /// The program answered, and was killed because it did not end: at the end of its grace, or with `late` when it had none.
    fn stop_timed_out(&mut self, late: Option<CtxError>) -> Result<(), Error> {
        late.map_or(Ok(()), |late| Err(late.into()))
    }
}

pub struct SubprocessTimes {
    pub start: Duration,
    /// How long the program may take to end. None gives it what is left of the time to start.
    pub stop: Option<Duration>,
}

enum Ask {
    Terminate,
    Kill,
}

/// The process as its task runs it. Dropped before the process ended, it kills it with all that it started.
struct Running {
    asks: mpsc::UnboundedSender<Ask>,
    ended: oneshot::Receiver<std::io::Result<ExitStatus>>,
}

impl Running {
    /// How the process ended, as Go prints it, or None when it ended well.
    async fn end(&mut self) -> Option<String> {
        match (&mut self.ended).await {
            Ok(ended) => Some(exit_of(&ended).error).filter(|failure| !failure.is_empty()),
            Err(_) => Some("wait: the process was lost".into()),
        }
    }

    async fn kill(&mut self) {
        let _ = self.asks.send(Ask::Kill);
        self.end().await;
    }
}

/// Runs until the process and all that writes to its errors have ended.
async fn run(
    mut child: Child,
    stderr: TailBuffer,
    mut asks: mpsc::UnboundedReceiver<Ask>,
) -> std::io::Result<ExitStatus> {
    let group = child.id().and_then(|id| i32::try_from(id).ok());
    let mut reading = pin!(stderr.read_from(child.stderr.take()));
    let (mut ended, mut read) = (None, false);
    loop {
        if read && let Some(ended) = ended {
            return ended;
        }
        tokio::select! {
            biased;
            status = child.wait(), if ended.is_none() => ended = Some(status),
            () = &mut reading, if !read => read = true,
            ask = asks.recv() => match ask {
                Some(Ask::Terminate) => {
                    if let Some(pid) = child.id() {
                        terminate(pid);
                    }
                }
                Some(Ask::Kill) | None => {
                    if let Some(group) = group {
                        process::end_group(group);
                    }
                    let ended = match ended {
                        Some(ended) => ended,
                        None => process::reap_group(&mut child).await,
                    };
                    if !read {
                        #[expect(clippy::disallowed_methods, reason = "it limits a process")]
                        let _ = tokio::time::timeout(PIPE_DRAIN_LIMIT, reading).await;
                    }
                    return ended;
                }
            },
        }
    }
}

fn terminate(pid: u32) {
    if let Ok(pid) = i32::try_from(pid) {
        // SAFETY: it takes two numbers, and the process was not waited for yet.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

/// Starts the program in a group of its own, waits until it answers, and ends it. `stderr` gets its errors when the command
/// pipes them.
#[expect(clippy::disallowed_methods, reason = "it limits a process")]
pub async fn run_subprocess(
    ctx: &CancelCtx,
    host: &dyn Host,
    wait_name: &str,
    mut command: process::Command,
    stderr: &TailBuffer,
    times: SubprocessTimes,
    program: &mut impl Subprocess,
) -> Result<(), Error> {
    command.process_group(0).kill_on_drop(true);
    let name = command.program().to_string_lossy().into_owned();
    let started = process::spawn(START_DEADLINE, command).await;
    let mut child = started.map_err(|err| attn_machine::run::start_error(&name, &err))?;
    program.started(&mut child);
    let (asks, asked) = mpsc::unbounded_channel();
    let (end, ended) = oneshot::channel();
    let group = child.id();
    let stderr = stderr.clone();
    let waiting = async move {
        let _ = end.send(run(child, stderr, asked).await);
    };
    if let Err(unstarted) = host.life().go_or_hand_back(wait_name, waiting) {
        if let Some(group) = group.and_then(|group| i32::try_from(group).ok()) {
            // SAFETY: it takes two numbers, and nobody has waited for the group's leader.
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        drop(unstarted);
        return Err(Stopping.into());
    }
    let mut running = Running { asks, ended };
    let (start, _limit) = ctx.with_timeout(times.start);
    while let Err(last) = program.poll(&start).await {
        tokio::select! {
            biased;
            waited = running.end() => {
                return Err(program.exited(waited.as_deref().unwrap_or("<nil>")));
            }
            late = start.done() => {
                running.kill().await;
                return Err(program.timed_out(last.unwrap_or_else(|| late.into())));
            }
            () = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
    if !program.stop() {
        let _ = running.asks.send(Ask::Terminate);
    }
    let waited = {
        let too_long = async {
            match times.stop {
                Some(grace) => {
                    let _ = ctx.wait(tokio::time::sleep(grace)).await;
                    None
                }
                None => Some(start.done().await),
            }
        };
        tokio::select! {
            biased;
            waited = running.end() => Ok(waited),
            late = too_long => Err(late),
        }
    };
    match waited {
        Ok(None) => Ok(()),
        Ok(Some(failure)) => program.stop_failed(&failure),
        Err(late) => {
            running.kill().await;
            program.stop_timed_out(late)
        }
    }
}
