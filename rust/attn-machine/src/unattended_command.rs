//! Shell lines that run with nobody there: no terminal, no input, a time limit, and an output that a file keeps.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::iter::Peekable;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::str::Chars;
use std::time::Duration;

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::os_error;
use attn_rt::golang::tolerant_text;
use attn_rt::{Clock, process};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin};
use tokio_util::sync::CancellationToken;

pub const LIMIT_TIMER: &str = "unattended-command-limit";
pub const GRACE_TIMER: &str = "unattended-command-grace";

/// How long a command has to end by itself after it was asked to.
const GRACE: Duration = Duration::from_secs(5);
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long the output is read on after the command ended, when a process that left its group still holds it.
const DRAIN_LIMIT: Duration = Duration::from_secs(1);

pub const OUTPUT_KEPT: usize = 256 * 1024;
const READ_AT_ONCE: usize = 32 * 1024;

/// Waits for a line before it carries out the command, so that nothing runs before the watcher knows the group. The command
/// itself has an empty input.
const ON_A_LINE: &str = r#"read -r _ || exit
exec 2>&1 </dev/null
exec /bin/sh -e -c "$1""#;

/// Ends the group that its first line names, unless a second line says that the group is gone. The process that starts this
/// holds its input open, so the input also ends when that process is gone, however it ended.
const WATCHER: &str = r#"read -r group || exit
read -r _ && exit
kill -TERM "-$group"
sleep "$1"
kill -KILL "-$group""#;

pub struct UnattendedCommand {
    pub dir: String,
    /// KEY=value for each variable, or None for the environment of this process.
    pub env: Option<Vec<String>>,
    pub run: String,
    pub limit: Duration,
    pub output: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandEnd {
    Exited(i32),
    Signalled(i32),
    TimedOut,
    Stopped,
}

impl CommandEnd {
    fn of(status: ExitStatus) -> CommandEnd {
        match (status.code(), status.signal()) {
            (Some(code), _) => CommandEnd::Exited(code),
            (None, signal) => CommandEnd::Signalled(signal.unwrap_or_default()),
        }
    }
}

/// Runs the command until it ends, its limit passes or `stop` is cancelled, and then ends what is left of its group.
pub async fn run_unattended(
    clock: &Clock,
    stop: &CancellationToken,
    command: UnattendedCommand,
) -> Result<CommandEnd, String> {
    let mut output = Output::new(command.output.clone())
        .await
        .map_err(|err| format!("keep the output: {}", os_error(&err)))?;
    let (mut shell, mut watched) = start(&command).await?;
    let printed = shell.stdout.take();
    let ending = async {
        let ended = end(clock, stop, command.limit, &mut shell).await;
        let _ = watched.write_all(b"\n").await;
        ended
    };
    let (ended, _) = process::drained(DRAIN_LIMIT, ending, output.keep(printed)).await;
    ended.map_err(|err| os_error(&err))
}

/// The started command, and the input of its watcher.
async fn start(command: &UnattendedCommand) -> Result<(Child, ChildStdin), String> {
    let failed = |err| format!("start in {}: {}", command.dir, os_error(&err));
    let grace = GRACE.as_secs().to_string();
    let mut watching = process::command("/bin/sh");
    watching
        .args(["-c", WATCHER, "attn", &grace])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    watching.own_session();
    let mut starting = process::command("/bin/sh");
    starting
        .args(["-c", ON_A_LINE, "attn", &command.run])
        .current_dir(&command.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(env) = &command.env {
        let entries = env.iter().filter_map(|entry| entry.split_once('='));
        starting.env_clear().envs(entries);
    }
    starting.own_session();
    let mut shell = process::spawn(START_LIMIT, starting)
        .await
        .map_err(failed)?;
    let mut watcher = process::spawn(START_LIMIT, watching)
        .await
        .map_err(failed)?;
    let group = shell.id().ok_or("the command's shell ended at once")?;
    let input = |child: &mut Child| child.stdin.take().ok_or("the shell has no input");
    let (mut go, mut watched) = (input(&mut shell)?, input(&mut watcher)?);
    let named = watched.write_all(format!("{group}\n").as_bytes()).await;
    named.map_err(failed)?;
    go.write_all(b"\n").await.map_err(failed)?;
    Ok((shell, watched))
}

async fn end(
    clock: &Clock,
    stop: &CancellationToken,
    limit: Duration,
    shell: &mut Child,
) -> std::io::Result<CommandEnd> {
    let mut limit = clock.new_timer(LIMIT_TIMER, limit);
    let cut_short = tokio::select! {
        ended = process::reap_group(shell) => return ended.map(CommandEnd::of),
        _ = limit.fired() => CommandEnd::TimedOut,
        () = stop.cancelled() => CommandEnd::Stopped,
    };
    let mut grace = clock.new_timer(GRACE_TIMER, GRACE);
    process::end_group_gently(shell, async move {
        grace.fired().await;
    })
    .await;
    Ok(cut_short)
}

/// The end of what the command printed, in a file that only its owner reads.
struct Output {
    path: PathBuf,
    size: usize,
}

impl Output {
    async fn new(path: PathBuf) -> std::io::Result<Output> {
        let made = path.clone();
        files::run(move |fs| {
            if let Some(dir) = made.parent() {
                fs.create_dir_all(dir, 0o700)?;
            }
            fs.write(&made, "", 0o600)
        })
        .await?;
        Ok(Output { path, size: 0 })
    }

    /// Reads on when the file takes no more, so that the command never waits for a reader.
    async fn keep(&mut self, printed: Option<impl AsyncRead + Unpin>) {
        let Some(mut printed) = printed else {
            return;
        };
        let mut part = vec![0; READ_AT_ONCE];
        while let Ok(read @ 1..) = printed.read(&mut part).await {
            let _ = self.append(part[..read].to_vec()).await;
        }
    }

    async fn append(&mut self, part: Vec<u8>) -> std::io::Result<()> {
        self.size += part.len();
        let shorten = self.size > 2 * OUTPUT_KEPT;
        let path = self.path.clone();
        files::run(move |fs| append(fs, &path, &part)).await?;
        if shorten {
            let path = self.path.clone();
            self.size = files::run(move |fs| shortened(fs, &path)).await?;
        }
        Ok(())
    }
}

fn append(fs: &Fs, path: &Path, part: &[u8]) -> std::io::Result<()> {
    let mut how = OpenOptions::new();
    how.append(true).create(true).mode(0o600);
    let mut file = fs.open(&how, path)?;
    let written = file.write_all(part);
    let closed = files::close(file);
    written.and(closed)
}

/// Keeps the last lines of the file, and answers with its new size.
fn shortened(fs: &Fs, path: &Path) -> std::io::Result<usize> {
    let kept = last_of(fs, path, OUTPUT_KEPT)?;
    let staged = path.with_extension("tmp");
    fs.write(&staged, &kept, 0o600)?;
    fs.rename(&staged, path)?;
    Ok(kept.len())
}

const LEFT_OUT: &str = "[attn left out the earlier output]\n";

/// The end of a file, from the start of a line, below a note when something is left out before it.
fn last_of(fs: &Fs, path: &Path, most: usize) -> std::io::Result<Vec<u8>> {
    let mut file = fs.open(OpenOptions::new().read(true), path)?;
    let size = file.metadata()?.len();
    let from = size.saturating_sub(most as u64);
    file.seek(SeekFrom::Start(from))?;
    let mut kept = Vec::new();
    file.take(most as u64).read_to_end(&mut kept)?;
    if from == 0 {
        return Ok(kept);
    }
    let line = kept.iter().position(|byte| *byte == b'\n');
    kept.drain(..line.map_or(0, |line| line + 1));
    kept.splice(..0, LEFT_OUT.bytes());
    Ok(kept)
}

/// Adds a line of attn's own to a kept output, on a line of its own.
pub fn note_in_output(fs: &Fs, path: &Path, note: &str) -> std::io::Result<()> {
    let ends = last_of(fs, path, 1).unwrap_or_default();
    let on_new_line = ends.is_empty() || ends.ends_with(b"\n");
    let start = if on_new_line { "" } else { "\n" };
    append(fs, path, format!("{start}[attn: {note}]\n").as_bytes())
}

/// The last `most` bytes of a kept output as plain text. None when none is kept.
pub fn read_output(fs: &Fs, path: &Path, most: usize) -> std::io::Result<Option<String>> {
    match last_of(fs, path, most) {
        Ok(kept) => Ok(Some(plain(&tolerant_text(&kept)))),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// The text without the sequences that color or move on a terminal. A line that was printed over is what it was last.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut line = 0;
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\x1b' => skip_sequence(&mut rest),
            '\r' if rest.peek().is_some_and(|next| *next != '\n') => plain.truncate(line),
            '\n' => {
                plain.push(c);
                line = plain.len();
            }
            '\t' => plain.push(c),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    plain
}

fn skip_sequence(rest: &mut Peekable<Chars>) {
    match rest.next() {
        Some('[') => while rest.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
        Some(']') => {
            while let Some(c) = rest.next() {
                if c == '\x07' {
                    return;
                }
                if c == '\x1b' {
                    rest.next_if_eq(&'\\');
                    return;
                }
            }
        }
        _ => {}
    }
}
