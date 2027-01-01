use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use serde_json::{Value, json};

use crate::door::send_line;
use crate::watched::HANG_GUARD;

/// Past the descriptors that the daemon gets, so that placing one never closes another.
const FREE_DESCRIPTOR: i32 = 10;

pub struct Daemon {
    pub pid: u32,
    said: Receiver<Option<io::Result<String>>>,
    exited: Receiver<ExitStatus>,
    lifeline: Option<File>,
}

impl Drop for Daemon {
    /// A daemon that a panic left running ends with its lifeline.
    fn drop(&mut self) {
        self.lifeline = None;
        let _ = self.exited.recv_timeout(HANG_GUARD);
    }
}

impl Daemon {
    /// Starts the daemon. Follow with [`Daemon::await_ready`], unless it dies at a crash point that it can reach before.
    pub fn start(
        program: &Path,
        dir: &Path,
        vars: &[(String, String)],
        app: &TcpListener,
    ) -> Daemon {
        let log = File::options()
            .create(true)
            .append(true)
            .open(dir.join("daemon.stderr"))
            .unwrap();
        let (ready, signal) = pipe();
        let (lifeline, holder) = pipe();
        let given = [&signal as &dyn AsRawFd, app, &lifeline].map(past_the_given);
        let handed = given.each_ref().map(AsRawFd::as_raw_fd);
        let mut command = Command::new(program);
        command
            .arg("daemon")
            .env_clear()
            .envs(vars.iter().cloned())
            .env("ATTN_DAEMON_READY_FD", "3")
            .env("ATTN_HARNESS_WS_LISTENER_FD", "4")
            .env("ATTN_HARNESS_LIFELINE_FD", "5")
            .current_dir(dir)
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        unsafe {
            command.pre_exec(move || {
                for (place, fd) in (3..).zip(handed) {
                    if libc::dup2(fd, place) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        drop((signal, given));
        let pid = child.id();
        let (told, exited) = channel();
        thread::spawn(move || told.send(child.wait().unwrap()));
        let (told, said) = channel();
        thread::spawn(move || told.send(BufReader::new(ready).lines().next()));
        Daemon {
            pid,
            said,
            exited,
            lifeline: Some(holder),
        }
    }

    pub fn await_ready(&self) {
        let said = self.said.recv_timeout(HANG_GUARD);
        let said = said.expect("the daemon's start");
        let said = said.map(|line| line.unwrap_or_default());
        assert_eq!(said.as_deref(), Some("ready"), "the daemon's start");
    }

    pub fn await_crash(self) {
        let status = self.exited.recv_timeout(HANG_GUARD);
        let status = status.expect("the daemon did not crash");
        let killed = status.signal() == Some(libc::SIGKILL);
        assert!(
            killed,
            "the daemon ended with {status} and not at its crash point"
        );
    }

    pub fn kill(self) {
        unsafe { libc::kill(self.pid.cast_signed(), libc::SIGKILL) };
        self.await_crash();
    }

    /// Waits until the daemon has stopped on its own.
    pub fn await_stopped(self) {
        let status = self.exited.recv_timeout(HANG_GUARD);
        assert_stopped(status.expect("the daemon did not stop on its own"));
    }

    pub fn stop(self) {
        if let Ok(status) = self.exited.try_recv() {
            panic!("the daemon ended before its stop: {status}");
        }
        unsafe { libc::kill(self.pid.cast_signed(), libc::SIGTERM) };
        let status = self.exited.recv_timeout(HANG_GUARD);
        assert_stopped(status.expect("the daemon outlived SIGTERM"));
    }
}

fn assert_stopped(status: ExitStatus) {
    let stopped = status.success() || status.signal() == Some(libc::SIGTERM);
    assert!(stopped, "the daemon ended with {status}");
}

fn pipe() -> (File, File) {
    let (reader, writer) = std::io::pipe().unwrap();
    (
        File::from(OwnedFd::from(reader)),
        File::from(OwnedFd::from(writer)),
    )
}

fn past_the_given(fd: &dyn AsRawFd) -> OwnedFd {
    unsafe {
        let copy = libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, FREE_DESCRIPTOR);
        assert!(copy >= 0, "{}", std::io::Error::last_os_error());
        OwnedFd::from_raw_fd(copy)
    }
}

/// Asks the hosts that outlived the daemon to end, and waits until each has closed its socket.
pub fn end_hosts(dir: &Path) {
    let refused: Vec<_> = registries(dir)
        .iter()
        .filter_map(|registry| end_host(registry).err())
        .collect();
    assert!(refused.is_empty(), "hosts did not end: {refused:?}");
}

/// Ends every host of the agents of chats at once, as when the machine runs out of memory.
pub fn kill_chat_hosts(dir: &Path) {
    let registries = registries(dir);
    let hosts = registries
        .iter()
        .filter(|registry| registry.starts_with(dir.join("harness-hosts")));
    let pids: Vec<_> = hosts
        .map(|host| {
            let entry: Value = serde_json::from_slice(&fs::read(host).unwrap()).unwrap();
            i32::try_from(entry["host_pid"].as_i64().unwrap()).unwrap()
        })
        .collect();
    assert!(!pids.is_empty(), "no chat has a host");
    for pid in pids {
        assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    }
}

fn end_host(registry: &Path) -> io::Result<()> {
    let Ok(entry) = fs::read(registry) else {
        return Ok(());
    };
    let entry: Value = serde_json::from_slice(&entry)?;
    let socket = entry["socket_path"].as_str().unwrap_or_default();
    let Ok(host) = UnixStream::connect(socket) else {
        return Ok(());
    };
    host.set_read_timeout(Some(HANG_GUARD))?;
    let hello = json!({
        "rpc_major": 1, "rpc_minor": 1, "daemon_instance_id": entry["daemon_instance_id"],
        "control_token": entry["control_token"],
    });
    for (method, params) in [("hello", hello), ("shutdown", json!({}))] {
        let request = json!({"type": "req", "id": method, "method": method, "params": params});
        send_line(&host, request)?;
    }
    let answers: Vec<_> = BufReader::new(host).lines().map_while(Result::ok).collect();
    let accepted = answers
        .last()
        .is_some_and(|last| last.contains("\"ok\":true"));
    let refusal = || io::Error::other(format!("{}: {answers:?}", registry.display()));
    accepted.then_some(()).ok_or_else(refusal)
}

fn registries(dir: &Path) -> Vec<PathBuf> {
    let entries = |dir: PathBuf| {
        let listed = fs::read_dir(dir).into_iter().flatten();
        listed.map(|entry| entry.unwrap().path())
    };
    ["pty-hosts", "harness-hosts"]
        .into_iter()
        .flat_map(|kind| entries(dir.join(kind)))
        .flat_map(|daemon| entries(daemon.join("hosts")))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect()
}
