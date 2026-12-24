//! Kills the process at a named point, for a test of what the next start makes of it.

use attn_rt::pausepoint;

fn armed(point: &str) -> bool {
    crate::config::trimmed_env("ATTN_CRASH_AT") == point
}

fn die() {
    unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
}

pub async fn at(point: &str) {
    if armed(point) {
        pausepoint::at(point).await;
        die();
        std::future::pending().await
    }
}

/// For code that runs on a thread of its own, such as a database closure.
pub fn at_blocking(point: &str) {
    if armed(point) {
        pausepoint::at_blocking(point);
        die();
        loop {
            std::thread::park();
        }
    }
}
