use attn_rt::files;

use super::system;

/// The working directory and the open files of one process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessPaths {
    pub pid: i32,
    pub name: String,
    pub paths: Vec<String>,
}

/// Every process of this machine's own user. Another user's process cannot be read, so it is left out.
// Receipt (s-gapd6w, 2026-12-16): on the Mac, 5 passes of Go's read 825 processes and about 12,000 paths in 81-135 ms of CPU
// each, where lsof needs 10.5-10.9 s for the same open files.
pub async fn read_process_paths() -> Result<Vec<ProcessPaths>, String> {
    files::run(system::process_paths).await
}

pub async fn read_process_command(pid: i32) -> Result<Vec<String>, String> {
    files::run(move |fs| system::process_command(fs, pid)).await
}
