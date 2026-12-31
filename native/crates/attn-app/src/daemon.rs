use std::path::PathBuf;
use std::process::{Command, Stdio};

use attn_client::StartFailure;

pub fn ensure() -> Result<(), StartFailure> {
    let attnd = bundled_attnd()?;
    let output = Command::new(&attnd)
        .args(["daemon", "ensure"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| {
            StartFailure::plain(format!("run {} daemon ensure: {error}", attnd.display()))
        })?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(StartFailure::plain(format!(
        "{} daemon ensure failed ({}): {}",
        attnd.display(),
        output.status,
        stderr.trim()
    )))
}

/// The command that installs the app with its daemon beside it.
pub(crate) const INSTALL: &str = "make install INSTANCE=<name>";

fn bundled_attnd() -> Result<PathBuf, StartFailure> {
    let exe = std::env::current_exe()
        .map_err(|error| StartFailure::plain(format!("locate this executable: {error}")))?;
    let attnd = exe.with_file_name("attnd");
    if attnd.is_file() {
        Ok(attnd)
    } else {
        Err(StartFailure::with_command(
            format!("no attnd beside {}; install the app with ", exe.display()),
            INSTALL,
        ))
    }
}
