use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind, Read};
use std::ops::{Deref, DerefMut};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::OnceLock;
use std::time::Duration;

use tokio::process::Child;
use tokio::sync::oneshot;

const LAUNCH: &str = "--attn-rt-launch";
const LAUNCH_REPORT: &str = "ATTN_RT_LAUNCH_REPORT";

struct Raised {
    original: libc::rlim_t,
    soft: libc::rlim_t,
    hard: libc::rlim_t,
    launcher: PathBuf,
}

static RAISED: OnceLock<Raised> = OnceLock::new();
static STARTING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// A process to start with [spawn]. Made by [command], so that every process the daemon starts gets the soft limit of
/// open files that the daemon itself started with.
pub struct Command {
    inner: tokio::process::Command,
    program: OsString,
    launched: bool,
}

impl Command {
    /// The program to run, which the inner command names only when no launcher stands in front of it.
    pub fn program(&self) -> &OsStr {
        &self.program
    }
}

impl Deref for Command {
    type Target = tokio::process::Command;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for Command {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

/// A process to start on the calling thread, made by [std_command], for work that blocks anyway.
pub struct StdCommand {
    inner: std::process::Command,
    launched: bool,
}

impl Deref for StdCommand {
    type Target = std::process::Command;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for StdCommand {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl StdCommand {
    #[allow(clippy::disallowed_methods)]
    pub fn spawn(&mut self) -> std::io::Result<std::process::Child> {
        start(
            &mut self.inner,
            self.launched,
            |command, fd| {
                command.env(LAUNCH_REPORT, fd);
            },
            std::process::Command::spawn,
            |child| {
                let _ = child.kill();
                let _ = child.wait();
            },
        )
    }
}

fn open_files() -> Option<libc::rlimit> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0).then_some(limit)
}

#[cfg(target_os = "macos")]
fn files_per_process() -> Option<libc::rlim_t> {
    let mut n: u32 = 0;
    let mut size = std::mem::size_of::<u32>();
    let name = c"kern.maxfilesperproc";
    let read = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut n).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (read == 0).then_some(libc::rlim_t::from(n))
}

#[cfg(not(target_os = "macos"))]
fn files_per_process() -> Option<libc::rlim_t> {
    None
}

/// Go's syscall init (syscall/rlimit.go, the cap in rlimit_darwin.go): the soft limit of open files rises to one below the
/// hard limit, so a soft limit of 1024, or 256 under launchd, does not run the daemon out of files. Call it first in main.
pub fn raise_open_files() {
    let Some(limit) = open_files() else { return };
    if limit.rlim_max == 0 || limit.rlim_cur >= limit.rlim_max - 1 {
        return;
    }
    let mut soft = limit.rlim_max - 1;
    if let Some(cap) = files_per_process() {
        soft = soft.min(cap);
    }
    let raised = libc::rlimit {
        rlim_cur: soft,
        rlim_max: limit.rlim_max,
    };
    let Ok(launcher) = launcher() else { return };
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } == 0 {
        let _ = RAISED.set(Raised {
            original: limit.rlim_cur,
            soft,
            hard: limit.rlim_max,
            launcher,
        });
    }
}

#[cfg(target_os = "linux")]
fn launcher() -> std::io::Result<PathBuf> {
    Ok(PathBuf::from("/proc/self/exe"))
}

#[cfg(not(target_os = "linux"))]
fn launcher() -> std::io::Result<PathBuf> {
    std::env::current_exe()
}

/// The soft limit to give back to a process, as Go's forkExec does (exec_linux.go, exec_libc2.go): only while the daemon's
/// limit is still the one [raise_open_files] set, so a limit that prlimit changed from outside reaches the process as it is.
fn to_restore() -> Option<&'static Raised> {
    let raised = RAISED.get()?;
    let now = open_files()?;
    (now.rlim_cur == raised.soft && now.rlim_max == raised.hard).then_some(raised)
}

/// A command for program, which [spawn] starts with the soft limit of open files that the daemon started with. Its
/// argv[0] is program unless arg0 changes it.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let program = program.as_ref();
    let (inner, launched) = prepared(program);
    Command {
        inner: inner.into(),
        program: program.into(),
        launched,
    }
}

/// [command] for a process that the calling thread starts and waits on.
pub fn std_command(program: impl AsRef<OsStr>) -> StdCommand {
    let (inner, launched) = prepared(program.as_ref());
    StdCommand { inner, launched }
}

#[allow(clippy::disallowed_methods)]
fn prepared(program: &OsStr) -> (std::process::Command, bool) {
    match to_restore() {
        Some(raised) => {
            let mut inner = std::process::Command::new(&raised.launcher);
            inner
                .arg0(program)
                .arg(LAUNCH)
                .arg(raised.original.to_string())
                .arg(program);
            (inner, true)
        }
        None => (std::process::Command::new(program), false),
    }
}

/// The launcher's side of [command]: when main runs as the launcher, it sets the soft limit it was given and becomes the
/// program, or reports why it could not. Call it first in main, before anything opens a file or reads the environment.
#[allow(clippy::disallowed_methods)]
pub fn launch_if_asked() {
    let mut args = std::env::args_os();
    let arg0 = args.next().unwrap_or_default();
    if args.next().as_deref() != Some(OsStr::new(LAUNCH)) {
        return;
    }
    let (Some(soft), Some(program)) = (args.next(), args.next()) else {
        std::process::exit(127);
    };
    let report = std::env::var(LAUNCH_REPORT)
        .ok()
        .and_then(|fd| fd.parse::<i32>().ok());
    if let Some(fd) = report {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    if let (Some(soft), Some(limit)) = (
        std::str::from_utf8(soft.as_bytes())
            .ok()
            .and_then(|soft| soft.parse::<libc::rlim_t>().ok()),
        open_files(),
    ) {
        let original = libc::rlimit {
            rlim_cur: soft,
            rlim_max: limit.rlim_max,
        };
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &original) };
    }
    let err = std::process::Command::new(&program)
        .arg0(arg0)
        .args(args)
        .env_remove(LAUNCH_REPORT)
        .exec();
    if let Some(fd) = report {
        let errno = err.raw_os_error().unwrap_or(libc::EINVAL).to_ne_bytes();
        unsafe { libc::write(fd, errno.as_ptr().cast(), errno.len()) };
    }
    std::process::exit(127);
}

/// Go's syscall.ForkLock, held for reading: no process starts until it is dropped. A process that is being started holds
/// every open file for a moment, and Linux refuses to run a program that somebody still has open for writing.
pub fn hold_starts() -> impl Drop {
    STARTING.lock()
}

/// Makes a pipe or a socket. A Mac first makes one that every process inherits and then marks it, so no process starts in
/// between: it would keep it open for as long as it runs.
async fn uninherited<T: Send + 'static>(
    make: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    if cfg!(target_os = "linux") {
        return make();
    }
    crate::files::run(move |_| {
        let _none_starts = hold_starts();
        make()
    })
    .await
}

pub async fn pipe() -> std::io::Result<(std::io::PipeReader, std::io::PipeWriter)> {
    uninherited(std::io::pipe).await
}

/// Two sockets that are connected to each other. They block.
#[allow(clippy::disallowed_types)]
pub async fn socket_pair() -> std::io::Result<(
    std::os::unix::net::UnixStream,
    std::os::unix::net::UnixStream,
)> {
    uninherited(std::os::unix::net::UnixStream::pair).await
}

/// Connects to a Unix socket.
#[allow(clippy::disallowed_types)]
pub async fn dial(path: &str) -> std::io::Result<tokio::net::UnixStream> {
    if cfg!(target_os = "linux") {
        return tokio::net::UnixStream::connect(path).await;
    }
    let path = path.to_string();
    let dialed = uninherited(|| std::os::unix::net::UnixStream::connect(path)).await?;
    dialed.set_nonblocking(true)?;
    tokio::net::UnixStream::from_std(dialed)
}

fn start<C, T>(
    command: &mut C,
    launched: bool,
    report_to: impl FnOnce(&mut C, String),
    spawn: impl FnOnce(&mut C) -> std::io::Result<T>,
    kill: impl FnOnce(&mut T),
) -> std::io::Result<T> {
    let alone = STARTING.lock();
    if !launched {
        return spawn(command);
    }
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(Error::last_os_error());
    }
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    report_to(command, write.as_raw_fd().to_string());
    let started = spawn(command);
    drop(write);
    drop(alone);
    let mut child = started?;
    let mut errno = [0u8; 4];
    let mut report = std::fs::File::from(read);
    let mut got = 0;
    while got < errno.len() {
        match report.read(&mut errno[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    if got == 0 {
        return Ok(child);
    }
    kill(&mut child);
    Err(Error::from_raw_os_error(i32::from_ne_bytes(errno)))
}

/// A started process on its way to who asked for it. Dropping it kills the process.
struct HandedOver(Option<Child>);

impl Drop for HandedOver {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.start_kill();
        }
    }
}

/// Starts a process on a thread that may block: the fork and the exec take as long as the disk and the kernel need. A
/// process that starts after the limit is killed, because nobody holds it.
#[allow(clippy::disallowed_methods)]
pub async fn spawn(limit: Duration, mut command: Command) -> std::io::Result<Child> {
    let (hand_over, started) = oneshot::channel::<std::io::Result<HandedOver>>();
    let starting = crate::files::run(move |_| {
        let started = start(
            &mut command.inner,
            command.launched,
            |command, fd| {
                command.env(LAUNCH_REPORT, fd);
            },
            tokio::process::Command::spawn,
            |child| {
                let _ = child.start_kill();
            },
        );
        let _ = hand_over.send(started.map(|child| HandedOver(Some(child))));
    });
    let started = async {
        starting.await;
        started.await
    };
    match tokio::time::timeout(limit, started).await {
        Ok(Ok(started)) => started.and_then(|mut handed| {
            let child = handed.0.take();
            child.ok_or_else(|| Error::other("the process was taken"))
        }),
        _ => Err(Error::new(
            ErrorKind::TimedOut,
            format!(
                "the process did not start within {}",
                crate::golang::duration_string(limit)
            ),
        )),
    }
}

/// Kills the group that a process leads, unless the process was waited for: from then on its number may be another's. A
/// process that is being forked at that instant can escape on macOS, and [reap_group] ends it.
pub fn kill_group(leader: &Child) {
    kill_group_of(leader.id());
}

/// Waits for a process that leads a group, and kills what is left of the group. On macOS 26.5.2 a process that was being
/// forked escaped a kill of its group in 239 of 620 trials, and in none once the group was killed again after its leader was
/// waited for.
pub async fn reap_group(leader: &mut Child) -> std::io::Result<ExitStatus> {
    let group = leader.id();
    let ended = leader.wait().await;
    kill_group_of(group);
    ended
}

fn kill_group_of(leader: Option<u32>) {
    if let Some(leader) = leader.and_then(|leader| i32::try_from(leader).ok()) {
        unsafe { libc::kill(-leader, libc::SIGKILL) };
    }
}

/// Waits for a process to end, and until `limit` after that for what reads its pipes: a process that it started can hold them
/// open. The second answer is None when the reading did not end in time.
pub async fn drained<E, R>(
    limit: Duration,
    ending: impl Future<Output = E>,
    reading: impl Future<Output = R>,
) -> (E, Option<R>) {
    let (mut ending, mut reading) = (pin!(ending), pin!(reading));
    let mut read = None;
    let ended = loop {
        tokio::select! {
            ended = &mut ending => break ended,
            all = &mut reading, if read.is_none() => read = Some(all),
        }
    };
    if read.is_none() {
        read = tokio::time::timeout(limit, reading).await.ok();
    }
    (ended, read)
}
