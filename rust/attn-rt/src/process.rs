use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind, Read};
use std::ops::{Deref, DerefMut};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::MetadataExt;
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
const FIRST_HANDED: RawFd = 3;

struct Raised {
    original: libc::rlim_t,
    soft: libc::rlim_t,
    hard: libc::rlim_t,
}

/// This program's own file, which can stand in front of the programs it starts. A Mac has only its path, where another
/// build can be by the time a process starts.
struct Launcher {
    path: PathBuf,
    file: (u64, u64),
}

impl Launcher {
    #[allow(clippy::disallowed_methods)]
    fn this() -> std::io::Result<Launcher> {
        let path = match cfg!(target_os = "linux") {
            true => PathBuf::from("/proc/self/exe"),
            false => std::env::current_exe()?,
        };
        let found = std::fs::metadata(&path)?;
        let file = (found.dev(), found.ino());
        Ok(Launcher { path, file })
    }

    #[allow(clippy::disallowed_methods)]
    fn is_there(&self) -> bool {
        cfg!(target_os = "linux")
            || std::fs::metadata(&self.path)
                .is_ok_and(|found| (found.dev(), found.ino()) == self.file)
    }
}

/// How a process gets the limit of open files it is to have and, on a Mac, only the descriptors that are for it. Linux
/// marks each descriptor as it opens it, and a Mac only afterwards, so a process that starts in between would keep it.
#[derive(Clone, Copy)]
struct Start {
    launched: bool,
    soft: Option<libc::rlim_t>,
    /// The first descriptor that is not for the process.
    others: RawFd,
}

static RAISED: OnceLock<Raised> = OnceLock::new();
static LAUNCHER: OnceLock<Launcher> = OnceLock::new();
static STARTING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// A process to start with [spawn]. Made by [command], so that every process the daemon starts gets the soft limit of
/// open files that the daemon itself started with.
pub struct Command {
    inner: tokio::process::Command,
    program: OsString,
    start: Start,
}

impl Command {
    /// Says that a pre_exec of the caller puts this many descriptors at 3 and up, for the program to find.
    pub fn hands_over(&mut self, descriptors: RawFd) -> &mut Command {
        self.start.others = FIRST_HANDED + descriptors;
        self
    }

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
    start: Start,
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
            self.start,
            |command| command,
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
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } == 0 {
        let _ = RAISED.set(Raised {
            original: limit.rlim_cur,
            soft,
            hard: limit.rlim_max,
        });
    }
}

/// The soft limit to give back to a process, as Go's forkExec does (exec_linux.go, exec_libc2.go): only while the daemon's
/// limit is still the one [raise_open_files] set, so a limit that prlimit changed from outside reaches the process as it is.
fn to_restore() -> Option<libc::rlim_t> {
    let raised = RAISED.get()?;
    let now = open_files()?;
    (now.rlim_cur == raised.soft && now.rlim_max == raised.hard).then_some(raised.original)
}

/// A command for program, which [spawn] starts with the soft limit of open files that the daemon started with. Its
/// argv[0] is program unless arg0 changes it.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let program = program.as_ref();
    let (inner, start) = prepared(program);
    Command {
        inner: inner.into(),
        program: program.into(),
        start,
    }
}

/// [command] for a process that the calling thread starts and waits on.
pub fn std_command(program: impl AsRef<OsStr>) -> StdCommand {
    let (inner, start) = prepared(program.as_ref());
    StdCommand { inner, start }
}

#[allow(clippy::disallowed_methods)]
fn prepared(program: &OsStr) -> (std::process::Command, Start) {
    let mut start = Start {
        launched: false,
        soft: to_restore(),
        others: FIRST_HANDED,
    };
    let launcher = LAUNCHER.get().filter(|_| start.is_needed());
    let Some(launcher) = launcher.filter(|launcher| launcher.is_there()) else {
        return (std::process::Command::new(program), start);
    };
    let mut inner = std::process::Command::new(&launcher.path);
    let soft = start.soft.map(|soft| soft.to_string());
    inner
        .arg0(program)
        .arg(LAUNCH)
        .arg(soft.unwrap_or_default())
        .arg(program);
    start.launched = true;
    (inner, start)
}

fn limit_open_files(soft: libc::rlim_t) {
    if let Some(limit) = open_files() {
        let original = libc::rlimit {
            rlim_cur: soft,
            rlim_max: limit.rlim_max,
        };
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &original) };
    }
}

fn close_on_exec(fd: RawFd) {
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
}

impl Start {
    fn is_needed(self) -> bool {
        self.soft.is_some() || !cfg!(target_os = "linux")
    }

    /// What the launcher does, in the process itself. It runs between fork and exec, so it allocates nothing.
    fn settle(self) {
        if !cfg!(target_os = "linux") {
            (self.others..unsafe { libc::getdtablesize() }).for_each(close_on_exec);
        }
        if let Some(soft) = self.soft {
            limit_open_files(soft);
        }
    }
}

/// The launcher's side of [command]: when main runs as the launcher, it sets the soft limit it was given and becomes the
/// program, or reports why it could not. From then on this program can be a launcher. Call it first in main, before
/// anything opens a file or reads the environment.
#[allow(clippy::disallowed_methods)]
pub fn launch_if_asked() {
    let mut args = std::env::args_os();
    let arg0 = args.next().unwrap_or_default();
    if args.next().as_deref() != Some(OsStr::new(LAUNCH)) {
        if let Ok(this) = Launcher::this() {
            let _ = LAUNCHER.set(this);
        }
        return;
    }
    let (Some(soft), Some(program)) = (args.next(), args.next()) else {
        std::process::exit(127);
    };
    let said = std::env::var(LAUNCH_REPORT).unwrap_or_default();
    let (report, others) = said.split_once(' ').unwrap_or_default();
    let (report, others) = (report.parse::<RawFd>().ok(), others.parse::<RawFd>().ok());
    if let Some(fd) = report {
        close_on_exec(fd);
    }
    if !cfg!(target_os = "linux")
        && let (Some(others), Ok(open)) = (others, std::fs::read_dir("/dev/fd"))
    {
        let names = open.filter_map(|fd| fd.ok()?.file_name().to_str()?.parse::<RawFd>().ok());
        let open: Vec<RawFd> = names.filter(|fd| *fd >= others).collect();
        open.into_iter().for_each(close_on_exec);
    }
    if let Some(soft) = soft.to_str().and_then(|soft| soft.parse().ok()) {
        limit_open_files(soft);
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

/// No process starts until it is dropped. For writing a program's file: a process that is being started holds every open
/// file for a moment, and Linux refuses to run a program that somebody still has open for writing. It blocks.
pub fn hold_starts() -> impl Drop {
    STARTING.lock()
}

fn start<C, T>(
    command: &mut C,
    how: Start,
    inner: impl Fn(&mut C) -> &mut std::process::Command,
    spawn: impl FnOnce(&mut C) -> std::io::Result<T>,
    kill: impl FnOnce(&mut T),
) -> std::io::Result<T> {
    let alone = STARTING.lock();
    if !how.launched {
        if how.is_needed() {
            let settled = move || {
                how.settle();
                Ok(())
            };
            unsafe { inner(command).pre_exec(settled) };
        }
        return spawn(command);
    }
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(Error::last_os_error());
    }
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    close_on_exec(read.as_raw_fd());
    let report = format!("{} {}", write.as_raw_fd(), how.others);
    inner(command).env(LAUNCH_REPORT, report);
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

/// A started process on its way to who asked for it. Dropping it kills the process, and the group that it leads.
struct HandedOver(Option<Child>);

impl Drop for HandedOver {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            if child.id().is_some_and(leads_a_group) {
                kill_group(child);
            }
            let _ = child.start_kill();
        }
    }
}

fn leads_a_group(process: u32) -> bool {
    i32::try_from(process).is_ok_and(|process| unsafe { libc::getpgid(process) } == process)
}

/// Starts a process on a thread that may block: the fork and the exec take as long as the disk and the kernel need. A
/// process that starts after the limit is killed, because nobody holds it.
#[allow(clippy::disallowed_methods)]
pub async fn spawn(limit: Duration, mut command: Command) -> std::io::Result<Child> {
    let (hand_over, started) = oneshot::channel::<std::io::Result<HandedOver>>();
    let starting = crate::files::run(move |_| {
        let started = start(
            &mut command.inner,
            command.start,
            tokio::process::Command::as_std_mut,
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
