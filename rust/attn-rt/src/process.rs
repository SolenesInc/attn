use std::io::{Error, ErrorKind};
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::sync::oneshot;

/// Starts a process on a thread that may block: the fork and the exec take as long as the disk and the kernel need. A
/// process that starts after the limit is killed, because nobody holds it.
#[allow(clippy::disallowed_methods)]
pub async fn spawn(limit: Duration, mut command: Command) -> std::io::Result<Child> {
    let (hand_over, started) = oneshot::channel();
    let starting = crate::files::run(move |_| {
        if let Err(Ok(mut late)) = hand_over.send(command.spawn()) {
            let _ = late.start_kill();
        }
    });
    let started = async {
        starting.await;
        started.await
    };
    match tokio::time::timeout(limit, started).await {
        Ok(Ok(started)) => started,
        _ => Err(Error::new(
            ErrorKind::TimedOut,
            format!(
                "the process did not start within {}",
                crate::golang::duration_string(limit)
            ),
        )),
    }
}
