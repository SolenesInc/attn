use std::fs::File;
use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::task::{Context, Poll, ready};

use attn_foundation::toolhome;
use attn_harness::headless;
use attn_rt::golang::tolerant_text;
use attn_rt::{BoxFuture, CancelCtx, Lifetime};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, BufReader, ReadBuf};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::watch;

use super::install::shell_word;
use super::{Client, Error, Failure};
use crate::bridge::{Raw, RawControl};
use crate::process::{Failure as Failed, Tool, finish, output, start};

/// What a command prints, line by line.
pub(super) type Lines<'a> = &'a mut (dyn FnMut(&str) + Send);

fn failed(failure: Failed, stderr: &[u8]) -> Error {
    let said = tolerant_text(stderr).into_owned();
    Error::from(Failure {
        exit_code: failure.code,
        stderr: if said.is_empty() { failure.text } else { said },
    })
}

pub(super) async fn run(ctx: &CancelCtx, tool: &Tool<'_>) -> Result<Vec<u8>, Error> {
    let printed = output(ctx, tool).await;
    if let Some(err) = ctx.err() {
        return Err(Error::from(err));
    }
    match printed.ended {
        Ok(()) => Ok(printed.stdout),
        Err(failure) => Err(failed(failure, &printed.stderr)),
    }
}

impl Client {
    fn is_default(&self) -> bool {
        self.instance.is_empty() || self.instance == "default"
    }

    pub fn install_path(&self) -> String {
        if self.is_default() {
            return "~/.local/bin/attn".into();
        }
        format!(
            "~/.local/share/attn-outpost-instances/{}/attn",
            self.instance
        )
    }

    pub(super) fn binary_path(&self) -> String {
        format!("\"{}\"", self.install_path().replacen('~', "$attn_root", 1))
    }

    pub(super) fn locate(&self) -> String {
        let target = format!("target={}; ", self.binary_path());
        if !self.home {
            return target;
        }
        target
            + r#"if [ ! -x "$target" ] && found=$(command -v attn); then target=$(readlink -f "$found"); fi; "#
    }

    fn command(&self, script: &str) -> Result<Tool<'static>, Error> {
        let mut whole = String::from(
            r#"attn_root="$HOME"; if [ -n "$ATTN_HARNESS_DATA_DIR" ] && [ -n "$ATTN_HARNESS_OUTPOST_INSTALL_ROOT" ]; then attn_root="$ATTN_HARNESS_OUTPOST_INSTALL_ROOT"; fi; "#,
        );
        let mut export = |name: &str, value: &str| whole += &format!("export {name}={value}; ");
        if !self.is_default() {
            export("ATTN_INSTANCE", &shell_word(&self.instance));
        }
        if toolhome::scratch() {
            export(toolhome::SCRATCH_ENV_VAR, "1");
        }
        if let Some(tasks) = headless::environment_override() {
            export(headless::ENV_VAR, &shell_word(&tasks));
        }
        whole += script;
        if whole.contains(['\n', '\r']) {
            let why = "remote script must contain no newlines";
            return Err(Error::from(why.to_string()));
        }
        let body = whole.replace('\'', r"'\''");
        let mut args = self.options(true);
        let rest = ["-o", "ControlMaster=no", "-T", "-a", "-x"];
        args.extend(rest.map(String::from));
        args.extend([self.destination.clone(), format!("sh -c '{body}'")]);
        Ok(Tool::new("ssh", args))
    }

    pub async fn run(&self, ctx: &CancelCtx, script: &str) -> Result<Vec<u8>, Error> {
        run(ctx, &self.command(script)?).await
    }

    /// Runs a command that reads the file, or nothing.
    pub async fn stream(
        &self,
        ctx: &CancelCtx,
        script: &str,
        stdin: Option<File>,
        line: Lines<'_>,
    ) -> Result<(), Error> {
        let tool = self.command(script)?;
        let stdin = stdin.map_or_else(Stdio::null, Stdio::from);
        let started = start(ctx, &tool, [stdin, Stdio::piped(), Stdio::piped()]).await;
        let mut child = started.map_err(|failure| match ctx.err() {
            Some(err) => Error::from(err),
            None => Error::from(failure.text),
        })?;
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let reading = async {
            tokio::join!(each_line(stdout, line), async {
                let mut said = Vec::new();
                if let Some(mut stderr) = stderr {
                    let _ = stderr.read_to_end(&mut said).await;
                }
                said
            })
        };
        let (ended, read) = finish(ctx, child, false, None, reading).await;
        if let Some(err) = ctx.err() {
            return Err(Error::from(err));
        }
        let (_, stderr) = read.unwrap_or_default();
        ended.map_err(|failure| {
            Error::from(Failure {
                exit_code: failure.code,
                stderr: tolerant_text(&stderr).into_owned(),
            })
        })
    }

    /// A connection to the daemon of that machine, which lasts until `ctx` ends or it is closed.
    pub async fn bridge(&self, ctx: &CancelCtx, life: &Lifetime) -> Result<Raw, Error> {
        let script = format!("exec {} _bridge", self.binary_path());
        self.pipe(ctx, life, &script).await
    }

    /// A connection on which the daemon of that machine is the one that dials.
    pub async fn reverse_bridge(&self, ctx: &CancelCtx, life: &Lifetime) -> Result<Raw, Error> {
        let script = format!(
            r#"target={}; [ -x "$target" ] || target=$(command -v attn) || {{ echo "attn is not installed on this machine" >&2; exit 127; }}; exec "$target" _reverse-bridge"#,
            self.binary_path()
        );
        self.pipe(ctx, life, &script).await
    }

    async fn pipe(&self, ctx: &CancelCtx, life: &Lifetime, script: &str) -> Result<Raw, Error> {
        let tool = self.command(script)?;
        let pipes = [Stdio::piped(), Stdio::piped(), Stdio::piped()];
        let started = start(ctx, &tool, pipes).await;
        let mut child = started.map_err(|failure| Error::from(failure.text))?;
        let stderr = child.stderr.take();
        let (tell, ended) = watch::channel(None);
        let read = PipeReader {
            stdout: child.stdout.take(),
            ended,
            failing: None,
        };
        let write = PipeWriter(child.stdin.take());
        let raw = Raw::new(read, write, self.destination.clone());
        let (ctx, control) = (ctx.clone(), raw.control());
        life.go("outpostSSH", async move {
            let failure = wait(&ctx, &control, child, stderr).await;
            tell.send_replace(Some(failure));
        });
        Ok(raw)
    }
}

async fn each_line(stdout: Option<ChildStdout>, line: Lines<'_>) {
    let Some(stdout) = stdout else { return };
    let mut stdout = BufReader::new(stdout);
    let mut read = Vec::new();
    while matches!(stdout.read_until(b'\n', &mut read).await, Ok(count) if count > 0) {
        let text = read.strip_suffix(b"\n").unwrap_or(&read);
        line(&tolerant_text(text.strip_suffix(b"\r").unwrap_or(text)));
        read.clear();
    }
}

/// How the ssh of a bridge failed. Closing the bridge ends the ssh, also while another process holds its error output.
async fn wait(
    ctx: &CancelCtx,
    control: &RawControl,
    child: tokio::process::Child,
    stderr: Option<tokio::process::ChildStderr>,
) -> Option<Failure> {
    let (closing, close) = ctx.with_cancel();
    let mut said = Vec::new();
    let reading = async {
        let Some(mut stderr) = stderr else { return };
        tokio::select! {
            _ = stderr.read_to_end(&mut said) => {}
            () = control.closed() => {}
        }
    };
    let ends = async {
        let (ended, _) = finish(&closing, child, false, None, reading).await;
        close.cancel();
        ended
    };
    let closes = async {
        tokio::select! {
            () = control.closed() => close.cancel(),
            _ = closing.done() => {}
        }
    };
    let (ended, ()) = tokio::join!(ends, closes);
    ended.err().map(|failure| Failure {
        exit_code: failure.code,
        stderr: tolerant_text(&said).into_owned(),
    })
}

/// The output of an ssh, whose end says how the ssh failed.
struct PipeReader {
    stdout: Option<ChildStdout>,
    ended: watch::Receiver<Option<Option<Failure>>>,
    failing: Option<std::sync::Mutex<BoxFuture<Option<Failure>>>>,
}

impl AsyncRead for PipeReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        to: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Some(stdout) = &mut self.stdout {
            let before = to.filled().len();
            ready!(Pin::new(stdout).poll_read(cx, to))?;
            if to.filled().len() > before || to.remaining() == 0 {
                return Poll::Ready(Ok(()));
            }
            self.stdout = None;
        }
        let mut ended = self.ended.clone();
        let failing = self.failing.get_or_insert_with(|| {
            std::sync::Mutex::new(Box::pin(async move {
                let ended = ended.wait_for(Option::is_some).await;
                ended.ok().and_then(|failure| failure.clone()).flatten()
            }))
        });
        let Ok(failing) = failing.get_mut() else {
            return Poll::Ready(Ok(()));
        };
        let failure = ready!(failing.as_mut().poll(cx));
        self.failing = None;
        Poll::Ready(failure.map_or(Ok(()), |failure| Err(io::Error::other(failure))))
    }
}

/// The input of an ssh, which ends when it is shut down.
struct PipeWriter(Option<ChildStdin>);

impl AsyncWrite for PipeWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut self.0 {
            Some(stdin) => Pin::new(stdin).poll_write(cx, data),
            None => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.0 {
            Some(stdin) => Pin::new(stdin).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.0 = None;
        Poll::Ready(Ok(()))
    }
}
