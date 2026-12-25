use std::fs::File;
use std::os::unix::process::ExitStatusExt;
use std::pin::pin;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;

use attn_rt::golang::text::os_error;
use attn_rt::process::Command;
use attn_rt::{BoxFuture, process};
use parking_lot::Mutex;
use tokio::process::Child;

use super::{Exit, Process, START_DEADLINE};
use crate::run::start_error;

/// Starts a command that writes to the log, or nowhere, and reads nothing. It leads its own process group, which ends with it,
/// when it is killed and when it exits on its own.
pub async fn start_command(
    mut command: Command,
    log: Option<File>,
) -> Result<Arc<ExecProcess>, String> {
    let (out, err) = match log {
        None => (Stdio::null(), Stdio::null()),
        Some(log) => {
            let again = log.try_clone().map_err(|err| os_error(&err))?;
            (log.into(), again.into())
        }
    };
    command.stdin(Stdio::null()).stdout(out).stderr(err);
    command.process_group(0);
    let name = command.program().to_string_lossy().into_owned();
    let started = process::spawn(START_DEADLINE, command).await;
    let child = started.map_err(|err| start_error(&name, &err))?;
    let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
    Ok(Arc::new(ExecProcess {
        child: Mutex::new(child).into(),
        pid: pid.unwrap_or_default(),
    }))
}

/// The lock is held for one poll or one signal, so a kill never reaches a group whose leader was collected.
pub struct ExecProcess {
    child: Arc<Mutex<Child>>,
    pid: i32,
}

impl ExecProcess {
    pub fn pid(&self) -> i32 {
        self.pid
    }
}

impl Process for ExecProcess {
    fn wait(&self) -> BoxFuture<Exit> {
        let child = self.child.clone();
        Box::pin(async move {
            let ended = std::future::poll_fn(|cx| {
                let mut child = child.lock();
                pin!(process::reap_group(&mut child)).poll(cx)
            })
            .await;
            exit_of(&ended)
        })
    }

    fn kill(&self) -> Result<(), String> {
        let child = self.child.lock();
        if child.id().is_none() {
            return Err("os: process already finished".into());
        }
        process::kill_group(&child);
        Ok(())
    }
}

/// How a command ended, from what waiting for it returned.
pub fn exit_of(ended: &std::io::Result<ExitStatus>) -> Exit {
    match ended {
        Err(err) => Exit {
            error: os_error(err),
            ..Exit::default()
        },
        Ok(status) => Exit {
            at: None,
            exit_code: status.code(),
            signal: status.signal().map(signal_name).unwrap_or_default(),
            error: describe(*status),
        },
    }
}

/// Empty for a command that succeeded.
pub fn describe(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(0), _) => String::new(),
        (Some(code), _) => format!("exit status {code}"),
        (None, signal) => {
            let dumped = if status.core_dumped() {
                " (core dumped)"
            } else {
                ""
            };
            format!(
                "signal: {}{dumped}",
                signal_name(signal.unwrap_or_default())
            )
        }
    }
}

/// In Go's words, which are the system's.
pub(crate) fn signal_name(signal: i32) -> String {
    let at = usize::try_from(signal).unwrap_or(usize::MAX);
    match SIGNALS.get(at) {
        Some(name) if !name.is_empty() => (*name).into(),
        _ => format!("signal {signal}"),
    }
}

#[cfg(target_os = "linux")]
const SIGNALS: [&str; 32] = [
    "",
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

#[cfg(target_os = "macos")]
const SIGNALS: [&str; 32] = [
    "",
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
