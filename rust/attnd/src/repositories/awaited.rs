use std::io::ErrorKind;

use attn_rt::files;
use attn_rt::golang::text::PathError;

use crate::daemon::Daemon;

impl Daemon {
    /// The profiles that watch a pull request. Nothing watches one yet.
    pub async fn pull_request_watch_profiles(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}

impl Daemon {
    /// The folder that a program starts in, once it is known to be there.
    pub async fn ready_directory(&self, cwd: &str) -> Result<String, String> {
        let cwd = cwd.trim().to_string();
        if cwd.is_empty() {
            return Err("launch names no directory to start in".into());
        }
        files::run(move |fs| match fs.metadata(&cwd) {
            Err(err) if err.kind() == ErrorKind::NotFound => Err(format!(
                "launch directory {cwd} is unavailable; the worktree sweep may have removed it before launch"
            )),
            Err(err) => Err(format!(
                "launch directory {cwd}: {}",
                PathError::new("stat", &cwd, err)
            )),
            Ok(info) if !info.is_dir() => {
                Err(format!("launch directory is not a directory: {cwd}"))
            }
            Ok(_) => Ok(cwd),
        })
        .await
    }
}
