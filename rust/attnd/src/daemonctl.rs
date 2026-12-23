use std::fs::File;
use std::io::Write;
use std::os::fd::FromRawFd;

const READY_FD_ENV: &str = "ATTN_DAEMON_READY_FD";
const HARNESS_LIFELINE_FD_ENV: &str = "ATTN_HARNESS_LIFELINE_FD";

pub struct StartupSignal {
    writer: Option<File>,
}

pub fn take_startup_signal() -> Result<StartupSignal, String> {
    let raw = std::env::var(READY_FD_ENV).unwrap_or_default();
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(StartupSignal { writer: None });
    }
    unsafe { std::env::remove_var(READY_FD_ENV) };
    let fd: i32 = raw
        .parse()
        .ok()
        .filter(|fd| *fd >= 3)
        .ok_or_else(|| format!("invalid daemon readiness fd {raw:?}"))?;
    close_on_exec(fd);
    Ok(StartupSignal {
        writer: Some(unsafe { File::from_raw_fd(fd) }),
    })
}

impl StartupSignal {
    pub fn ready(&mut self) {
        self.send("ready");
    }

    pub fn fail(&mut self, message: &str) {
        self.send(&format!("error:{message}"));
    }

    pub fn already_running(&mut self) {
        self.send("already-running");
    }

    fn send(&mut self, line: &str) {
        if let Some(mut writer) = self.writer.take() {
            let _ = writeln!(writer, "{line}");
        }
    }
}

#[allow(clippy::disallowed_methods)]
pub fn exit_when_harness_goes() -> Result<(), String> {
    let raw = std::env::var(HARNESS_LIFELINE_FD_ENV).unwrap_or_default();
    let raw = raw.trim().to_string();
    if raw.is_empty() {
        return Ok(());
    }
    unsafe { std::env::remove_var(HARNESS_LIFELINE_FD_ENV) };
    let fd: i32 = raw
        .parse()
        .ok()
        .filter(|fd| *fd >= 3)
        .ok_or_else(|| format!("invalid {HARNESS_LIFELINE_FD_ENV} {raw:?}"))?;
    close_on_exec(fd);
    let mut lifeline = unsafe { File::from_raw_fd(fd) };
    std::thread::Builder::new()
        .name("harness-lifeline".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            let _ = std::io::copy(&mut lifeline, &mut std::io::sink());
            eprintln!("attn daemon: the test process that started it is gone; exiting");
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
