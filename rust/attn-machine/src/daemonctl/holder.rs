#[cfg(target_os = "linux")]
pub use linux::pid_holds_pid_file;
#[cfg(target_os = "macos")]
pub use macos::pid_holds_pid_file;

#[cfg(target_os = "linux")]
mod linux {
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt;

    use attn_rt::files;
    use attn_rt::golang::text::PathError;

    /// Whether the process has the pid file open.
    pub async fn pid_holds_pid_file(pid: i32, pid_path: &str) -> Result<bool, String> {
        let pid_path = pid_path.to_string();
        files::run(move |fs| {
            let target = fs.metadata(&pid_path).map_err(|err| {
                let err = PathError::new("stat", &pid_path, err);
                format!("stat {pid_path}: {err}")
            })?;
            let dir = format!("/proc/{pid}/fd");
            let open = match fs.list(&dir) {
                Ok(open) => open,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::NotFound | ErrorKind::PermissionDenied
                    ) =>
                {
                    return Ok(false);
                }
                Err(err) => {
                    let err = PathError::new("open", &dir, err);
                    return Err(format!("read {dir}: {err}"));
                }
            };
            let is_target = |path| {
                let open = fs.metadata(path);
                open.is_ok_and(|open| open.dev() == target.dev() && open.ino() == target.ino())
            };
            Ok(open.iter().any(is_target))
        })
        .await
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::process::Stdio;

    use attn_rt::golang::text::os_error;
    use attn_rt::{golang, process};
    use tokio::process::Command;

    use crate::run::start_error;
    use crate::supervise::{START_DEADLINE, exit_of};

    const LSOF: &str = "/usr/sbin/lsof";

    /// Whether the process has the pid file open.
    pub async fn pid_holds_pid_file(pid: i32, pid_path: &str) -> Result<bool, String> {
        let failed = |why: String| format!("lsof -t {pid_path}: {why}");
        let mut command = Command::new(LSOF);
        command.args(["-t", "--", pid_path]);
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let started = process::spawn(START_DEADLINE, command).await;
        let child = started.map_err(|err| failed(start_error(LSOF, &err)))?;
        let ran = child.wait_with_output().await;
        let ran = ran.map_err(|err| failed(os_error(&err)))?;
        let holders = String::from_utf8_lossy(&ran.stdout);
        if !ran.status.success() {
            if ran.status.code() == Some(1) && holders.is_empty() {
                return Ok(false);
            }
            let why = exit_of(&Ok(ran.status)).error;
            let said = String::from_utf8_lossy(&ran.stderr);
            return Err(failed(format!("{why} (stderr: {})", said.trim())));
        }
        for line in holders
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let holder: Result<i32, _> = line.parse();
            let holder = holder
                .map_err(|_| failed(format!("unexpected output line {}", golang::quote(line))))?;
            if holder == pid {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
