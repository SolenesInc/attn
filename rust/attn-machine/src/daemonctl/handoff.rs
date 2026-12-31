use std::fs::File;
use std::io::Write;
use std::os::fd::FromRawFd;

use attn_rt::golang;

use super::{HARNESS_LIFELINE_FD_ENV, HARNESS_WS_LISTENER_FD_ENV, READY_FD_ENV};

const HARNESS_DIAG_LISTENER_FD_ENV: &str = "ATTN_HARNESS_DIAG_LISTENER_FD";

/// The descriptors of the listeners that a test process hands to this daemon. Empty where it hands none.
pub struct HarnessListeners {
    pub websocket: String,
    pub diagnostics: String,
}

/// Takes them out of the environment, so that no child looks for a descriptor that it does not have. Call it before the
/// process has threads.
pub fn take_harness_listeners() -> HarnessListeners {
    let take = |name| {
        let fd = std::env::var(name).unwrap_or_default();
        unsafe { std::env::remove_var(name) };
        fd.trim().to_string()
    };
    HarnessListeners {
        websocket: take(HARNESS_WS_LISTENER_FD_ENV),
        diagnostics: take(HARNESS_DIAG_LISTENER_FD_ENV),
    }
}

/// Tells whoever started this daemon how the start went, once.
#[derive(Default)]
pub struct StartupSignal {
    writer: Option<File>,
}

/// Takes the descriptor that a variable names out of the environment, so that no child inherits it. Call it before the
/// process has threads.
fn take_fd(name: &str) -> Result<Option<File>, String> {
    let raw = std::env::var(name).unwrap_or_default();
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    unsafe { std::env::remove_var(name) };
    let digits = raw.bytes().all(|b| b.is_ascii_digit());
    let fd: Option<i32> = raw.parse().ok().filter(|fd| digits && *fd >= 3);
    let fd = fd.ok_or_else(|| golang::quote(raw))?;
    close_on_exec(fd);
    Ok(Some(unsafe { File::from_raw_fd(fd) }))
}

/// Call it before the process has threads.
pub fn take_startup_signal() -> Result<StartupSignal, String> {
    let writer = take_fd(READY_FD_ENV);
    let writer = writer.map_err(|raw| format!("invalid daemon readiness fd {raw}"))?;
    Ok(StartupSignal { writer })
}

impl StartupSignal {
    pub fn ready(&mut self) -> std::io::Result<()> {
        self.send("ready")
    }

    pub fn fail(&mut self, message: &str) {
        let _ = self.send(&format!("error:{message}"));
    }

    pub fn already_running(&mut self) {
        let _ = self.send("already-running");
    }

    fn send(&mut self, line: &str) -> std::io::Result<()> {
        match self.writer.take() {
            Some(mut writer) => writer.write_all(format!("{line}\n").as_bytes()),
            None => Ok(()),
        }
    }
}

/// Ends the process once the test process that started it is gone. Call it before the process has threads.
pub fn exit_when_harness_goes() -> Result<(), String> {
    let lifeline = take_fd(HARNESS_LIFELINE_FD_ENV);
    let lifeline = lifeline.map_err(|raw| format!("invalid {HARNESS_LIFELINE_FD_ENV} {raw}"))?;
    let Some(mut lifeline) = lifeline else {
        return Ok(());
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "test handoff watcher uses a dedicated thread before runtime shutdown"
    )]
    std::thread::Builder::new()
        .name("harness-lifeline".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            let _ = std::io::copy(&mut lifeline, &mut std::io::sink());
            #[expect(
                clippy::print_stderr,
                reason = "only a daemon that a test started gets here, and the test reads it"
            )]
            {
                eprintln!("attn daemon: the test process that started it is gone; exiting");
            }
            std::process::exit(1);
        })
        .map_err(|err| err.to_string())?;
    Ok(())
}

pub fn close_on_exec(fd: i32) {
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
}
