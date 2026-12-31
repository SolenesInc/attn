use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind, Read};
use std::ops::{Deref, DerefMut};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::OnceLock;
use std::time::Duration;

use tokio::process::Child;
use tokio::runtime::Handle;
use tokio::sync::oneshot;

const LAUNCH: &str = "--attn-rt-launch";
const LAUNCH_REPORT: &str = "ATTN_RT_LAUNCH_REPORT";
const LAUNCH_DIR: &str = "ATTN_RT_LAUNCH_DIR";
const ABOVE_STDIO: RawFd = 3;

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
    fn this() -> std::io::Result<Launcher> {
        let path = match cfg!(target_os = "linux") {
            true => PathBuf::from("/proc/self/exe"),
            false => std::env::current_exe()?,
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "process wrapper owns process spawning and launcher checks"
        )]
        let found = std::fs::metadata(&path)?;
        let file = (found.dev(), found.ino());
        Ok(Launcher { path, file })
    }

    fn is_there(&self) -> bool {
        if cfg!(target_os = "linux") {
            return true;
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "process wrapper owns process spawning and launcher checks"
        )]
        let found = std::fs::metadata(&self.path);
        found.is_ok_and(|found| (found.dev(), found.ino()) == self.file)
    }
}

/// How a process gets the limit of open files it is to have and, on a Mac, only the descriptors that are for it. Linux
/// marks each descriptor as it opens it, and a Mac only afterwards, so a process that starts in between would keep it.
struct Start {
    launched: bool,
    soft: Option<libc::rlim_t>,
    handed: Vec<OwnedFd>,
}

static RAISED: OnceLock<Raised> = OnceLock::new();
static LAUNCHER: OnceLock<Launcher> = OnceLock::new();
/// Held from the fork until the launcher runs, and never while a folder is entered or a program is looked for: those can lie
/// on a disk that does not answer.
static STARTING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// A process to start with [spawn]. Made by [command], so that every process the daemon starts gets the soft limit of
/// open files that the daemon itself started with.
pub struct Command {
    inner: tokio::process::Command,
    program: OsString,
    start: Start,
}

impl Command {
    /// Hands an open file over to the program and returns the number at which the program finds it. It keeps the number that
    /// it has here: a file put at a chosen number can overwrite the pipe on which a failed start is reported.
    pub fn hands_over(&mut self, fd: RawFd) -> std::io::Result<RawFd> {
        let own = match unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, ABOVE_STDIO) } {
            -1 => return Err(Error::last_os_error()),
            own => unsafe { OwnedFd::from_raw_fd(own) },
        };
        let number = own.as_raw_fd();
        self.start.handed.push(own);
        Ok(number)
    }

    /// Gives the program a session of its own, which it leads and which has no terminal, so nothing that it starts can ask
    /// anybody through one.
    pub fn own_session(&mut self) {
        let lead = || match unsafe { libc::setsid() } {
            -1 => Err(Error::last_os_error()),
            _ => Ok(()),
        };
        unsafe { self.inner.pre_exec(lead) };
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
    pub fn spawn(mut self) -> std::io::Result<std::process::Child> {
        #[expect(
            clippy::disallowed_methods,
            reason = "process wrapper owns process spawning and launcher checks"
        )]
        let spawn = std::process::Command::spawn;
        start(
            &mut self.inner,
            self.start,
            |command| command,
            spawn,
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

fn prepared(program: &OsStr) -> (std::process::Command, Start) {
    let mut start = Start {
        launched: false,
        soft: to_restore(),
        handed: Vec::new(),
    };
    let Some(launcher) = LAUNCHER.get().filter(|launcher| launcher.is_there()) else {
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

fn keep_on_exec(fd: RawFd) -> std::io::Result<()> {
    match unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } {
        -1 => Err(Error::last_os_error()),
        _ => Ok(()),
    }
}

/// What the launcher does, in the process itself. It runs between fork and exec, so it allocates nothing.
fn settle(soft: Option<libc::rlim_t>) {
    if !cfg!(target_os = "linux") {
        (ABOVE_STDIO..unsafe { libc::getdtablesize() }).for_each(close_on_exec);
    }
    if let Some(soft) = soft {
        limit_open_files(soft);
    }
}

/// The launcher's side of [command]: when main runs as the launcher, it sets the soft limit it was given, enters the
/// program's folder and becomes the program, or reports why it could not. From then on this program can be a launcher. Call it first in main, before
/// anything opens a file or reads the environment.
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
    let passed: Vec<RawFd> = said.split(' ').filter_map(|fd| fd.parse().ok()).collect();
    let report = passed.first().copied();
    if let Some(fd) = report {
        close_on_exec(fd);
    }
    if !cfg!(target_os = "linux") && report.is_some() {
        #[expect(
            clippy::disallowed_methods,
            reason = "process wrapper owns process spawning and launcher checks"
        )]
        let open = std::fs::read_dir("/dev/fd");
        if let Ok(open) = open {
            let names = open.filter_map(|fd| fd.ok()?.file_name().to_str()?.parse::<RawFd>().ok());
            let strangers = names.filter(|fd| *fd >= ABOVE_STDIO && !passed.contains(fd));
            let strangers: Vec<RawFd> = strangers.collect();
            for fd in strangers {
                unsafe { libc::close(fd) };
            }
        }
    }
    if let Some(soft) = soft.to_str().and_then(|soft| soft.parse().ok()) {
        limit_open_files(soft);
    }
    let entered = std::env::var_os(LAUNCH_DIR).map_or(Ok(()), std::env::set_current_dir);
    let err = match entered {
        Ok(()) =>
        {
            #[expect(
                clippy::disallowed_methods,
                reason = "process wrapper owns process spawning and launcher checks"
            )]
            std::process::Command::new(&program)
                .arg0(arg0)
                .args(args)
                .env_remove(LAUNCH_REPORT)
                .env_remove(LAUNCH_DIR)
                .exec()
        }
        Err(err) => err,
    };
    if let Some(fd) = report {
        let errno = err.raw_os_error().unwrap_or(libc::EINVAL).to_ne_bytes();
        unsafe { libc::write(fd, errno.as_ptr().cast(), errno.len()) };
    }
    std::process::exit(127);
}

/// No process starts until it is dropped. For writing a program's file: a process that is being started holds every open
/// file for a moment, and Linux refuses to run a program that somebody still has open for writing. It blocks.
#[must_use = "keep the guard until the program file is closed"]
pub fn hold_starts() -> impl Drop {
    STARTING.lock()
}

/// Looks at the folder and the program of a process that no launcher starts, so that a disk which does not answer holds up
/// this thread and not the start that follows under the lock.
fn wait_for_the_disk(command: &std::process::Command) {
    let dir = command.get_current_dir().unwrap_or(Path::new(""));
    #[expect(
        clippy::disallowed_methods,
        reason = "process wrapper owns process spawning and launcher checks"
    )]
    let _ = std::fs::metadata(dir);
    #[expect(
        clippy::disallowed_methods,
        reason = "process wrapper owns process spawning and launcher checks"
    )]
    let _ = std::fs::metadata(dir.join(command.get_program()));
}

fn named_from_any_process(dir: PathBuf) -> PathBuf {
    match dir.strip_prefix("/proc/self") {
        Ok(rest) => Path::new("/proc")
            .join(std::process::id().to_string())
            .join(rest),
        Err(_) => dir,
    }
}

fn start<C, T>(
    command: &mut C,
    how: Start,
    inner: impl Fn(&mut C) -> &mut std::process::Command,
    spawn: impl FnOnce(&mut C) -> std::io::Result<T>,
    kill: impl FnOnce(&mut T),
) -> std::io::Result<T> {
    if !how.launched {
        wait_for_the_disk(inner(command));
    } else if let Some(dir) = inner(command).get_current_dir() {
        let dir = named_from_any_process(std::path::absolute(dir)?);
        inner(command).current_dir("/").env(LAUNCH_DIR, dir);
    }
    let handed: Vec<RawFd> = how.handed.iter().map(OwnedFd::as_raw_fd).collect();
    let numbers = handed.iter().map(|fd| format!(" {fd}")).collect::<String>();
    let settles = !how.launched && (how.soft.is_some() || !cfg!(target_os = "linux"));
    if settles || !handed.is_empty() {
        let into_place = move || {
            if settles {
                settle(how.soft);
            }
            handed.iter().copied().try_for_each(keep_on_exec)
        };
        unsafe { inner(command).pre_exec(into_place) };
    }
    let alone = STARTING.lock();
    if !how.launched {
        return spawn(command);
    }
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(Error::last_os_error());
    }
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    close_on_exec(read.as_raw_fd());
    let report = format!("{}{numbers}", write.as_raw_fd());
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
struct HandedOver {
    child: Option<Child>,
    runtime: Handle,
}

impl Drop for HandedOver {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if !child.id().is_some_and(leads_a_group) {
            let _ = child.start_kill();
            return;
        }
        kill_group(&child);
        #[expect(
            clippy::disallowed_methods,
            reason = "process wrapper owns process spawning and launcher checks"
        )]
        self.runtime
            .spawn(async move { reap_group(&mut child).await });
    }
}

fn leads_a_group(process: u32) -> bool {
    i32::try_from(process).is_ok_and(|process| unsafe { libc::getpgid(process) } == process)
}

/// Starts a process on a thread that nothing else needs: the program and its folder can lie on a disk that never answers. A
/// process that starts after the limit is killed, because nobody holds it.
pub async fn spawn(limit: Duration, mut command: Command) -> std::io::Result<Child> {
    let (hand_over, started) = oneshot::channel::<std::io::Result<HandedOver>>();
    let runtime = Handle::current();
    let starting = crate::files::outside(move |_| {
        let _entered = runtime.enter();
        #[expect(
            clippy::disallowed_methods,
            reason = "it is where processes start, and it limits them"
        )]
        let spawn = tokio::process::Command::spawn;
        let started = start(
            &mut command.inner,
            command.start,
            tokio::process::Command::as_std_mut,
            spawn,
            |child| {
                let _ = child.start_kill();
            },
        );
        let _ = hand_over.send(started.map(|child| HandedOver {
            child: Some(child),
            runtime: runtime.clone(),
        }));
    });
    let started = async {
        starting.await;
        started.await
    };
    match crate::realtime::io_timeout(limit, started).await {
        Ok(Ok(started)) => started.and_then(|mut handed| {
            let child = handed.child.take();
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
    if let Some(group) = group_of(leader) {
        kill_members(group);
    }
}

/// Asks every process of the group to end, and waits until none is left or `patience` ends. What is left then is killed.
/// The leader must not have been waited for before.
pub async fn end_group_gently(leader: &mut Child, patience: impl Future<Output = ()>) {
    let Some(group) = group_of(leader) else {
        return;
    };
    signal_members(group, libc::SIGTERM);
    let emptied = async {
        let _ = leader.wait().await;
        while signal_members(group, 0) {
            crate::realtime::io_sleep(GROUP_POLL).await;
        }
    };
    tokio::select! {
        () = emptied => return,
        () = patience => {}
    }
    end_group(group);
    let _ = leader.wait().await;
}

/// Waits for a process that leads a group, and kills what is left of the group until it has no member.
pub async fn reap_group(leader: &mut Child) -> std::io::Result<ExitStatus> {
    let group = group_of(leader);
    let ended = leader.wait().await;
    if let Some(group) = group {
        end_group(group);
    }
    ended
}

/// Kills a group until it has no member. Its leader may have ended, as long as a member still holds the group's number.
pub fn end_group(group: i32) {
    if !kill_members(group) {
        return;
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "it limits the end of processes, also after a stop"
    )]
    Handle::current().spawn(async move {
        let emptied = async {
            while kill_members(group) {
                crate::realtime::io_sleep(GROUP_RETRY).await;
            }
        };
        let _ = crate::realtime::io_timeout(GROUP_LIMIT, emptied).await;
    });
}

// 2026-12-26, macOS 26.5.2, 24 trials at once: a process that a child of the leader was forking outlived the kill of its
// group and a second one after the leader was waited for in 47 of 4,800 trials, and in none of 4,800 when the kill was
// repeated each millisecond until the group was empty, which took 6.1 ms at most.
const GROUP_RETRY: Duration = Duration::from_millis(1);
const GROUP_LIMIT: Duration = Duration::from_secs(1);
const GROUP_POLL: Duration = Duration::from_millis(20);

fn group_of(leader: &Child) -> Option<i32> {
    leader.id().and_then(|leader| i32::try_from(leader).ok())
}

/// Whether the group had a member. macOS answers EPERM for a group that holds only zombies.
fn signal_members(group: i32, signal: i32) -> bool {
    let reached = unsafe { libc::kill(-group, signal) } == 0;
    reached || Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

fn kill_members(group: i32) -> bool {
    signal_members(group, libc::SIGKILL)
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
        read = crate::realtime::io_timeout(limit, reading).await.ok();
    }
    (ended, read)
}

/// Gives the system the memory that was freed and that glibc still holds. macOS has a call for it too, which gave nothing back
/// from the 60 MB that closed chats left in half-empty pages (Mac, 2026-12-28).
pub fn hand_back_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0)
    };
}
